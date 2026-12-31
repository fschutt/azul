# Azlin architecture

Bullets are the rules, and the numbered headings are stable section numbers that the code cites. A footnote marker such
as `[^raft]` after a technical term explains the term and jumps to the footnote block at the end of this file. Tables
are in the companion file [`tables.md`](tables.md), and the open questions of the design itself are listed in
section 10.

This is one self-contained document for the whole system. Earlier decisions it builds on are in
tables.md (section 14), so nothing here depends on another planning file.

**Status**: the target design. The single-cluster map store of §2.10-2.17 is largely built today; the rest is not.

**Legend**:
- **(est.)** = an estimate that the end-of-build measurements replace.
- **(unverified)** = a fact not checked.
- **(open question: ...)** = undecided; section 10 lists all of them.

## Contents

- [1. The three layers](#1-the-three-layers)
  - [1.1 Who runs what](#11-who-runs-what)
  - [1.2 Rules that keep the layers apart](#12-rules-that-keep-the-layers-apart)
  - [1.3 Glossary](#13-glossary)
  - [1.4 Engineering rules (code in every layer)](#14-engineering-rules-code-in-every-layer)
- [2. Storage layer: nodes, rollout, discovery, protocol, data path](#2-storage-layer-nodes-rollout-discovery-protocol-data-path)
  - [2.1 The target](#21-the-target)
  - [2.2 Rollout: install the ISO, paste a join code, approve](#22-rollout-install-the-iso-paste-a-join-code-approve)
  - [2.3 Discovery and first contact](#23-discovery-and-first-contact)
  - [2.4 The metadata group and the session plane](#24-the-metadata-group-and-the-session-plane)
  - [2.5 The protocol: `azlin/1` over QUIC (the only binding)](#25-the-protocol-azlin1-over-quic-the-only-binding)
  - [2.6 Write modes (a), (b), (c)](#26-write-modes-a-b-c)
  - [2.7 Reads](#27-reads)
  - [2.8 The optimization catalogue (each behind a switch; defaults set at the end)](#28-the-optimization-catalogue-each-behind-a-switch-defaults-set-at-the-end)
  - [2.9 On a real home uplink](#29-on-a-real-home-uplink)
  - [2.10 Placement, coding schemes and replication across zones and regions](#210-placement-coding-schemes-and-replication-across-zones-and-regions)
  - [2.11 The map in detail](#211-the-map-in-detail)
  - [2.12 Writes and reads in the store](#212-writes-and-reads-in-the-store)
  - [2.13 Repair, backfill, scrub](#213-repair-backfill-scrub)
  - [2.14 Disks: the lifecycle of used disks](#214-disks-the-lifecycle-of-used-disks)
  - [2.15 On one disk: layout, needles, index, XFS](#215-on-one-disk-layout-needles-index-xfs)
  - [2.16 The metadata group's tables, quota, garbage, protection](#216-the-metadata-groups-tables-quota-garbage-protection)
  - [2.17 Stage 0 and the off-site copy](#217-stage-0-and-the-off-site-copy)
  - [2.18 Hardware](#218-hardware)
  - [2.19 Operator keys and approvals](#219-operator-keys-and-approvals)
  - [2.20 Releases and images](#220-releases-and-images)
  - [2.21 Self-hosting at home: one PC from a USB stick](#221-self-hosting-at-home-one-pc-from-a-usb-stick)
  - [2.22 Storage media: measured speed, tiers and tape](#222-storage-media-measured-speed-tiers-and-tape)
- [3. Storage layer: network surface, DDoS floor, WireGuard, reach without UDP, fair use, reports and legal orders](#3-storage-layer-network-surface-ddos-floor-wireguard-reach-without-udp-fair-use-reports-and-legal-orders)
  - [3.1 The surface](#31-the-surface)
  - [3.2 Goal](#32-goal)
  - [3.3 The numbers that decide it](#33-the-numbers-that-decide-it)
  - [3.4 Layers](#34-layers)
  - [3.5 The gate: WireGuard's trick on QUIC](#35-the-gate-wireguards-trick-on-quic)
  - [3.6 WireGuard: operator admin and node-to-node](#36-wireguard-operator-admin-and-node-to-node)
  - [3.7 Reach without UDP: OPEN](#37-reach-without-udp-open)
  - [3.8 Fair use: throttling only under congestion](#38-fair-use-throttling-only-under-congestion)
  - [3.9 Reports, legal orders and the legal contact](#39-reports-legal-orders-and-the-legal-contact)
- [4. Storage layer: control plane, databases, metrics](#4-storage-layer-control-plane-databases-metrics)
  - [4.1 Databases: one writer each](#41-databases-one-writer-each)
  - [4.2 Connections: Turso or plain libsql](#42-connections-turso-or-plain-libsql)
  - [4.3 Metrics: compute, storage, network (one row per node per minute)](#43-metrics-compute-storage-network-one-row-per-node-per-minute)
- [5. Storage layer: the data model](#5-storage-layer-the-data-model)
  - [5.1 Principles](#51-principles)
  - [5.2 The model](#52-the-model)
  - [5.3 Registry: accounts, members, devices](#53-registry-accounts-members-devices)
  - [5.4 Spaces](#54-spaces)
  - [5.5 Keys](#55-keys)
  - [5.6 What a removal costs](#56-what-a-removal-costs)
  - [5.7 Content: chunks, packs, delta sync](#57-content-chunks-packs-delta-sync)
  - [5.8 Durability: retention, locks, residency, integrity](#58-durability-retention-locks-residency-integrity)
  - [5.9 The team log and the space chains](#59-the-team-log-and-the-space-chains)
  - [5.10 The account policy (set by `policy_set`; groups inherit and may only tighten)](#510-the-account-policy-set-by-policy_set-groups-inherit-and-may-only-tighten)
  - [5.11 Access: entitlements, credentials, assertions, attestations](#511-access-entitlements-credentials-assertions-attestations)
  - [5.12 Sharing: links, requests, external members](#512-sharing-links-requests-external-members)
  - [5.13 Sync: events, watch, push, append logs, peers](#513-sync-events-watch-push-append-logs-peers)
  - [5.14 Audit](#514-audit)
  - [5.15 Metadata and IP privacy](#515-metadata-and-ip-privacy)
  - [5.16 Derived data and on-device search (storage hooks only)](#516-derived-data-and-on-device-search-storage-hooks-only)
  - [5.17 Erasure and the user's rights](#517-erasure-and-the-users-rights)
- [6. Apps layer](#6-apps-layer)
  - [6.1 Principles](#61-principles)
  - [6.2 How services are built and where they run](#62-how-services-are-built-and-where-they-run)
  - [6.3 Mail](#63-mail)
  - [6.4 Meet](#64-meet)
  - [6.5 Chat](#65-chat)
  - [6.6 Calendar, contacts, notes, tasks](#66-calendar-contacts-notes-tasks)
  - [6.7 On-device intelligence (an app feature; storage hooks in 5.16)](#67-on-device-intelligence-an-app-feature-storage-hooks-in-516)
  - [6.8 App principals and attested key release](#68-app-principals-and-attested-key-release)
  - [6.9 Service databases, column by column](#69-service-databases-column-by-column)
  - [6.10 AzDrive's sync engine](#610-azdrives-sync-engine)
  - [6.11 `drive.azlin.io`: AzDrive in the browser](#611-driveazlinio-azdrive-in-the-browser)
  - [6.12 Footholds: attacks on users that leave the encryption alone](#612-footholds-attacks-on-users-that-leave-the-encryption-alone)
  - [6.13 ShareDot pages: small apps inside a space](#613-sharedot-pages-small-apps-inside-a-space)
- [7. Identity, teams and keys (IAM)](#7-identity-teams-and-keys-iam)
  - [7.1 Who the user is: AzWorkspace's first question](#71-who-the-user-is-azworkspaces-first-question)
  - [7.2 The model: RBAC on a group hierarchy](#72-the-model-rbac-on-a-group-hierarchy)
  - [7.3 Connecting the company's identity](#73-connecting-the-companys-identity)
  - [7.4 Keys on devices](#74-keys-on-devices)
  - [7.5 Enrollment and recovery that an attacker cannot use](#75-enrollment-and-recovery-that-an-attacker-cannot-use)
  - [7.6 Escrow and the key agent](#76-escrow-and-the-key-agent)
  - [7.7 Networks, device management, versions](#77-networks-device-management-versions)
  - [7.8 Secrets: who holds them, when they rotate](#78-secrets-who-holds-them-when-they-rotate)
  - [7.9 Storage for teams](#79-storage-for-teams)
  - [7.10 The editor notifies (content); the metadata group notifies (security)](#710-the-editor-notifies-content-the-metadata-group-notifies-security)
  - [7.11 Offboarding: one action, a resumable checklist](#711-offboarding-one-action-a-resumable-checklist)
- [8. AzWorkspace](#8-azworkspace)
  - [8.1 The business model](#81-the-business-model)
  - [8.2 How it speaks](#82-how-it-speaks)
  - [8.3 From zero to a working workspace (the business owner's path)](#83-from-zero-to-a-working-workspace-the-business-owners-path)
  - [8.4 Discovery and profiles](#84-discovery-and-profiles)
  - [8.5 Managing the workspace](#85-managing-the-workspace)
  - [8.6 The final acceptance test](#86-the-final-acceptance-test)
  - [8.7 White label: your domain, Azlin's storage](#87-white-label-your-domain-azlins-storage)
- [9. What goes away](#9-what-goes-away)
  - [9.1 What goes away from the storage layer](#91-what-goes-away-from-the-storage-layer)
- [10. Open questions](#10-open-questions)
- [11. Build plan](#11-build-plan)
  - [11.1 Phase 1: storage layer](#111-phase-1-storage-layer)
  - [11.2 Phase 2: apps layer](#112-phase-2-apps-layer)
  - [11.3 Phase 3: AzWorkspace](#113-phase-3-azworkspace)
- [12. Measured at the end, risks](#12-measured-at-the-end-risks)
- [13. References (web pages)](#13-references-web-pages)
- [14. Earlier decisions this document builds on](#14-earlier-decisions-this-document-builds-on)

---

## 1. The three layers

**The goal**: a workspace that beats Google Workspace on storage size and entry price with the same everyday
features, while every app does its work on the client and the servers stay as dumb as possible.

There are three layers, built in this order. No application ever runs on a storage node.

1. **Storage** (built first). It stores sealed objects[^sealed-object], enforces signed[^digital-signature] membership
   and capabilities[^capability], and heals itself. It knows nothing about mail, meetings, chat or calendars.
2. **Apps** (built second). Client apps on devices make up this layer, plus a few services that exist only where a
   server must act. Each service is a separate product with its own database. A service never runs on a storage node,
   is testable alone, and does not need storage to do its job.
3. **AzWorkspace** (built last). It is the user's graphical user interface (GUI). It sets everything up on the user's
   own accounts and then manages the team.

```mermaid
flowchart TB
  subgraph L3["3. AzWorkspace: the user's GUI"]
    AW["setup from zero, deploys services, writes DNS, admin console"]
  end
  subgraph L2["2. Apps"]
    CL["client apps on devices"]
    SV["services: meet, mail ingress and relay, identity, key agent, sync agent"]
  end
  subgraph L1["1. Storage"]
    LIB["storage client library: protocol, keys, spaces, team log"]
    RL["company relay: TCP in, UDP out (optional, design open)"]
    ND["storage nodes: UDP only"]
    CP["control plane: 8 databases, payments, AzCtl"]
  end
  AW --> SV
  AW --> LIB
  CL --> LIB
  SV -. "only to store or read user data, never required" .-> LIB
  LIB -- "gated QUIC over UDP" --> ND
  LIB -- "when UDP is unavailable" --> RL
  RL --> ND
  ND --> CP
```

### 1.1 Who runs what

- **Storage**
  - Azlin runs `storage.azlin.io`: the nodes, the control plane[^control-plane], the payments service (`pay.azlin.io`)
    and the push relay[^push-notification]. Azlin also runs a static page on `azlin.io`, and `drive.azlin.io` on
    Fly.io[^fly-io], which serves AzDrive for the browser and bridges its packets (6.11).
  - The customer runs: optionally a self-hosted cluster (with AzCtl); or a white-label[^white-label] front end on its
    own domain over Azlin's storage (8.7); a relay inside its own network.
  - The user's devices hold every key and do all encryption and decryption.
- **Apps**
  - Azlin runs `meet.azlin.io`, the public meet service, and `mail.azlin.io`, AzMail for the browser as static files,
    a front end only (6.3).
  - The customer runs: domain, Domain Name System (DNS)[^dns], Cloudflare account, mail ingress[^mail-ingress]
    and sending relay, meet in org mode, identity service, key agent, directory sync agent[^directory-sync-agent].
  - The user's devices run search, transcription, reminders and notifications.
- **Never** (Azlin does none of these): mail, identity, keys, employee directories, reselling domains.

Further points:
- Azlin sells storage and runs only the few shared services that a workspace cannot run alone.
- Azlin never runs mail and is not a reseller.
- The user owns their accounts: Cloudflare, domain, DNS, mail ingress.
- **AzCtl** is the operator app for technical people. It runs a storage cluster. For Azlin, it also runs Azlin's other
  operator services: payments, the push relay and the deploy of `meet.azlin.io`.
- One AzCtl runs several clusters. Each cluster is a "project" with its own keys, databases and colour (2.19).
- **AzWorkspace** is the graphical user interface (GUI) for non-technical people. It is used both for setup and as the
  team's admin console. The two apps (AzCtl and AzWorkspace) stay separate.
- One AzWorkspace manages several workspaces (8.5).

### 1.2 Rules that keep the layers apart

1. **Storage nodes run storage only.** A storage node runs no app, no service and no Transmission Control Protocol
   (TCP)[^tcp] listener. The only outbound TCP goes to the control databases (libsql[^libsql] over HTTPS). Health checks
   (`ping`) and the push relay go over `azlin/1`.
2. **Storage is app-agnostic.** No table, verb, role, map role or database names an app. A new need of an app becomes a
   generic storage feature (a capability[^capability], a member kind, a log op (operation), a record type), designed in
   section 5 first.
3. **Apps reach storage only through the protocol**, using the client library. They never touch a database and never
   hold a node role.
4. **A service owns its database.** Storage's databases are storage's own.
5. **Services do not need storage at runtime.** Devices are the integration point: they carry signed[^digital-signature]
   proofs to services (member assertions, single sign-on (SSO)[^sso] attestations) and move data between them.
6. **AzWorkspace deploys and configures; it serves nothing.**
7. **Authority is a signature, never a row.** The key that signs depends on the kind of authority:
   - maps: the map key;
   - entitlements: the payments key;
   - membership and policy: the admins' device keys;
   - delegated jobs: the key named in a signed `delegate` entry;
   - operator actions that take access away (link blocks, bans, legal holds[^legal-hold], revocations): the operator
     key (4.1).

   A database or node writer can neither grant access nor take it away.
8. **No customer Internet Protocol (IP) address** reaches a disk, a database, a log that leaves random-access memory
   (RAM), telemetry[^telemetry] or an audit record, in any layer (R1-R4, section 5.15).

### 1.3 Glossary

- **storage node**: a server booted from the azinit ISO[^iso-image].
- **seed node**: a node DNS[^dns] lists for first contact. Not to be confused with the **node seed**, a node's secret
  from which its keys derive.
- **metadata group**: the Raft[^raft] group that holds `meta.db` (one file: the object index and the registry); one per
  cluster at first; its voters are picked among the servers the map makes eligible (`meta_eligible`).
- **map**: the signed[^digital-signature] cluster map: datacenters, servers, disks, rule, voters, roles.
- **epoch**[^epoch]: numbered with its subject: map epoch, secret epoch, space key epoch, policy epoch.
- **account**: the billing and admin unit; kinds `personal`, `family`, `team`, `business`.
- **workspace**: an account plus its domain and its services.
- **space**: the unit of keys, membership, policy and sync. Not to be confused with "drive", which is the account.
- **member**: a person, or an app principal[^principal] (`kind = app`), in an account.
- **managed member**: a business member whose keys the company can recover through escrow[^key-escrow]. Not to be
  confused with a managed **device**, which is enrolled in the company's mobile device management (MDM)[^mdm].
- **chunk**: a content-defined[^content-defined-chunking] piece of a file, ~1 MiB (mebibyte)[^mib] average. Not to be
  confused with a **pack**, the 4 MiB storage object that chunks are packed into.
- **stripe**: the store's coding unit: up to 4 MiB of an object, coded `k + m` into shards[^erasure-coding]; a pack is
  one stripe. Not to be confused with a chunk or a pack.
- **relay**: a network forwarder: QUIC[^quic] packets in over Transmission Control Protocol (TCP)[^tcp], out over User
  Datagram Protocol (UDP)[^udp]; it reads nothing. Not to be confused with **AzMail's bridge**, a local service inside
  AzMail on the desktop that lets Thunderbird, Apple Mail, Outlook or Thunderbird read Azlin mail, calendars and
  contacts, decrypting locally (IMAP[^imap], SMTP[^smtp], CalDAV[^caldav], CardDAV[^carddav] on
  127.0.0.1[^loopback-address]).
- **payments**: Azlin's service behind `pay.azlin.io` that confirms payments and signs entitlements[^entitlement]. Not
  to be confused with the shop, which is the screen in the apps.
- **team log**: the account's signed, hash-chained[^hash-chain] log of members, devices, roles, groups, policies and
  delegations. Not to be confused with a space's own membership chain (section 5.9).
- **member assertion**: a short-lived statement from the metadata group: "device D is an active member M of account A,
  groups G". Not to be confused with a single sign-on (SSO)[^sso] attestation: from the identity service, "this is
  subject S".
- **escrow**: a company recovery key that can open managed members' keys.
- **key agent**: the customer's headless[^headless] service for automatic approvals and escrow participation.
- **v1**: the first version of formats and protocol (contract 4), complete. Not to be confused with **launch**, the
  first public release (section 11).

### 1.4 Engineering rules (code in every layer)

These rules govern how code is written in the node, the client library, the services and the apps' storage code. The
rules come from TigerBeetle's TigerStyle and its object-storage client (13).

1. **I/O (input and output) is a parameter.** Every component takes its network, disk, clock and randomness as an
   interface. Production passes the real one; tests pass a simulated one driven by a seeded
   generator[^deterministic-simulation], so a failing seed replays exactly.
   - In this design: the disk interface of each disk actor[^actor] (2.15), noq's[^noq] socket under turmoil's[^turmoil]
     network, the services' ports (6.2).
2. **The simulator injects every fault the real world has**: network (loss, delay, reordering, duplicates, partitions),
   disk (torn[^torn-write] and short writes, a flush that lies, writes at the wrong offset, sector errors, flipped
   bits, slow and vanishing disks), clock (skew, jumps), process (a crash at any point, a restart with or without its
   disks).
   - In this design: the store's fault layer runs inside the deterministic simulation as well as in the chaos
     runs[^chaos-testing], so "nothing acknowledged is lost" (6.10 V1) and "corruption is found and healed" (V5) hold
     for every seed.
3. **Protocol code is a pure codec**[^codec]: bytes in, bytes and decisions out, no I/O inside. Every parser has a fuzz
   target[^fuzzing]. Every client is tested against our own implementation of the other side.
   - In this design: `azlin/1` framing and headers, the map, the team log, the event derivation (5.13); the client
     library against the node in the simulator.
4. **Everything has a limit, stated up front**: connections, streams, sessions, `watch` streams, queued events, bytes in
   flight, buffers, threads, retries, loop iterations. Limits come from the signed `node_config` and are read once at
   start. At a limit the code refuses (`overloaded`, `retry_after`); no queue, table or thread count grows without
   bound.
   - In this design: the limits table (2.5); one bounded queue per watcher (5.13); a fixed set of threads per disk
     (2.15).
5. **The hot path[^hot-path] does not allocate memory.** Buffers for shards, packets and disk batches are allocated at
   start, sized from rule 4's limits, and reused.
   - In this design: the shard path in the node and the client's pipeline (2.8); the QUIC[^quic] library allocates
     internally, which is accepted.
6. **Nothing on the request path blocks.** No Domain Name System (DNS)[^dns] lookup, no control-database call, no
   `fsync`[^fsync] on a network worker. Host names are resolved at start and then on a fixed interval, whatever the
   record's time to live (TTL)[^ttl]. Database calls run in their own tasks; requests read cached copies.
   - In this design: the nodes' control databases and the push relay; disk work runs on each disk's own threads (2.15).
7. **Work runs at its own pace.** Periodic work runs on fixed ticks; events from outside are queued and handled at the
   next tick, in batches. A burst outside never becomes a burst inside.
   - In this design: metrics and heartbeats[^heartbeat] each minute (4.3), the event feed and `watch` delivery per tick
     (5.13), repair from its queue (2.13).
8. **Every expensive step is batched.**
   - In this design: one `fdatasync`[^fdatasync] per disk batch (2.15); one Raft[^raft] append and one SQLite
     transaction per batch of requests (2.4); one commit for many files (6.10 E7).
9. **New credentials are tested before they are used.** A rotated[^key-rotation] token, a moved database or a new key
   is tried first (a read, a write of the node's own row, a handshake). Until the test passes the old one stays, and the
   failure shows in the status line.
   - In this design: `azctl db rotate` and `db move` (4.1), the credential key's rotation (2.4), the
     preshared-key[^preshared-key] exchange (3.6).
10. **Every error has one class**: fatal, retry, retry elsewhere, retry after a delay. The class belongs to the status
    code, so every client and language binding[^language-binding] retries the same way, a bounded number of times, with
    jittered backoff[^jittered-backoff].
    - In this design: the status table (2.5).
11. **Invariants are asserted in production.**[^assertion] A broken invariant in the store or the metadata group stops
    that process rather than writing wrong data: the node goes out and the cluster repairs around it. Assertions are
    cheap checks, never I/O. Raft apply is the exception to "the node goes out": every voter applies the same entry, so
    the leader dry-runs each batch before appending it (2.4).
    - In this design: the store's write and read paths, Raft apply, placement.
12. **Recovery time bounds size.** When rebuilding a failed part takes longer than the time between failures, a cluster
    spirals down.
    - In this design: a server's raw size is capped by a one-week rebuild (2.18); a new voter installs a
      snapshot[^snapshot] in minutes (2.4).
13. **Estimate, measure, then optimize.** Every design carries a rough number (est.); the end round measures it against
    the raw limit (the disks' sequential rate, User Datagram Protocol (UDP)[^udp] with generic segmentation offload
    (GSO)[^gso] per core, `fdatasync` per batch); an optimization stays only if it beats its baseline (12). Profiles
    (flame graphs[^flame-graph]) decide where to look.
14. **Few dependencies, every one reviewed.** A new dependency in the node needs a reason a small module of ours cannot
    meet; every crate[^crate] passes cargo-vet[^cargo-vet] and `deny.toml`[^cargo-deny]. The scope stays what we use.
    - In this design: no S3[^s3] and no HTTP on nodes.

---

## 2. Storage layer: nodes, rollout, discovery, protocol, data path

### 2.1 The target

1. **Rollout = install the ISO[^iso-image], supply a join code, approve.** Every server boots the same
   signed[^digital-signature] image. Nobody logs in to it.
2. **Clients know one name** (`storage.azlin.io`), or one profile for a self-hosted cluster.
3. **UDP (User Datagram Protocol)[^udp] `azlin/1` only.** AzDrive and azinit speak one native protocol over QUIC[^quic].
   No S3[^s3], no HTTP, no compatibility layer.
4. **The storage API distributes itself.** Sessions run in the metadata group. Prices come from the seeds; the shop is a
   screen in the apps; a small payments service behind `pay.azlin.io` confirms payments. A cluster may also be free or
   invite-only (2.4).
5. **Three write modes, chosen per upload; reads go direct.**
6. **The deep optimizations are the program.** Each one sits behind a switch, and the end round sets the defaults.
7. **Dead to scanners[^port-scanner], unbothered by ~1 Gbps (gigabits per second) of junk.**
8. **WireGuard[^wireguard] is used for operator admin and node-to-node traffic only.**
9. **Build first, measure at the end.**

### 2.2 Rollout: install the ISO, paste a join code, approve

**Once per environment**, using AzCtl on the operator's machine:

1. **Databases**: create the eight databases **empty** (through the Turso[^turso] API or sqld[^sqld] namespaces) and one
   token per writer with exactly the permissions of section 4.1. Nothing else.
   - **Each database's schema is created and migrated[^schema-migration] by its writer**, not by AzCtl at setup:
     - the nodes create and migrate `fleet`, `tele` and `bulk` (the metadata group's leader does it, under a
       lease[^lease]);
     - AzCtl creates and migrates `ctl`, `rel` and `ops`;
     - the payments service creates and migrates `accounts` and `biz`.
   - Migrations are versioned and forward-only, and safe in a running cluster: expand first (new tables and columns that
     old code ignores), switch code, then contract a release later. One writer migrates at a time; the others wait for
     the new version.
   - **Every node checks its tokens at boot**: it can reach each database, it has the rights it needs, and it has no
     more (for example, a read-only `ctl` token must not be able to write). If a check fails, the node refuses to start
     and says exactly what is wrong on its console status line.
2. **Keys**: the map key and the release keys stay in the Keychain[^keychain] (2.19). The payments key lives in the
   payments service, or in the Keychain for a cluster without payments (2.4).
3. **Genesis map**: the first map holds the cluster id, the placement rule and an empty server list, and is
   signed[^digital-signature] with the map key.
4. **DNS** (Domain Name System[^dns]): TXT records[^txt-record] only (2.3), set through a typed DNS provider or by hand.
5. **Join codes**: `azctl server join-code --count N --profile P --dc D --expires 14d` makes each new server's
   `node.json`. Approvals: `azctl server approve <id>` or the AzCtl graphical user interface (GUI).
6. **The first server** joins like every later one. `azctl cluster create` (AzCtl's "New cluster") does steps 1-4 with
   an empty server list and makes the cluster's recovery kit (2.19). Approving the first server makes it storage and the
   first voter. A home cluster without control databases: see 2.21.

**How a server joins: a join code pushed in `node.json`, then an approval.** This is a push design. The operator
carries the secret to the server, and a new server never asks another server to let it in.

- **The join code** lets a new server ask to join, and nothing else. AzCtl makes one per server, inside that server's
  `node.json` (see "Configuring a node" below). It carries no private key and no lasting trust. Its fields:
  - **cluster id, environment**: which cluster to ask.
  - **anchor**: the hash of the cluster's root key, which vouches for each map-key generation (2.19): what a valid map
    is signed under.
  - **join endpoint**: the URL of the cluster's `fleet` database and its token: the same token every node uses for
    `fleet`. Every row in `fleet` is signed by the node that wrote it and checked by its readers, so the token grants no
    authority (4.1).
  - **one join code**: a one-time random code. AzCtl keeps its hash in `ctl` with the profile, datacenter and expiry,
    and, for a server ordered through a provider's API, the address the provider reported. It matches a join request to
    the `node.json` it came from.
- **The request goes through the database, never through a node.** A new server talks to no storage node before
  approval, so no node runs a join listener.
- **The approval** is the operator signing a new map version that names the server, with the map key from the Keychain
  (Touch ID[^touch-id]). Only an approval makes a server part of the cluster.
  - Whoever controls Turso can write rows (fake join requests, fake map rows), but nodes accept only map versions signed
    by the map key. No server of theirs ever receives data, a vote or a secret.
  - **Approval does not wait for burn-in[^burn-in]**: an approved server holds no shards until a disk has passed its
    burn-in or quick check (2.14).

**Per server**:

```mermaid
sequenceDiagram
  autonumber
  actor O as Operator
  participant A as AzCtl
  participant F as fleet database
  participant N as New server with the ISO
  O->>A: Add server, with profile and datacenter
  A-->>O: node.json with its join code, as a kernel line, a file or provider user-data
  O->>N: boot the ISO with node.json
  N->>N: azinit as PID 1 makes its own key and prints its status line with a check code and a QR code
  N->>F: join request with the join code: key, inventory, datacenter, signed with its key
  F-->>A: the request appears, with a notification
  O->>A: scan the check code from the console, or let AzCtl check the key at the provider's address
  A->>A: sign a map version adding the server, with the map key, Touch ID
  A->>F: the answer: the node's database tokens sealed to its key
  F-->>N: the node reads its answer and its signed map
  Note over N: WireGuard peering opens, the disks run burn-in or the quick check, then take shards
```

- **Before approval** the server has nothing:
  - no WireGuard[^wireguard] peering with other nodes;
  - no shards, no vote, no credential secrets, no database tokens.

  With the `fleet` token it can add its request and read the answer, and write nothing anyone trusts.
- **At approval, in the same boot**, the node reads its answer from `fleet`: the `ctl` and `rel` read tokens and the
  `tele` and `bulk` tokens, each sealed to its key[^sealed-box], and the map version that names it. It keeps the `fleet`
  token from its `node.json`, does not restart, and goes from pending to running. Later renewals and
  rotations[^key-rotation] arrive in the endpoints document (4.1).
- **Checking that it is the right server** stops someone with a leaked `node.json` from slipping in their own machine:
  - **at the console**: the status line shows an 8-character check code derived from the node's key, and its QR code.
    AzCtl on the phone or desktop scans it, or the operator types it;
  - **without a console**, for servers ordered through a provider's API: AzCtl pings the address the provider reported,
    with the key from the request (`azctl ping`); only the matching key at that address passes, and many such servers
    are approved with one signature;
  - **two requests with the same join code** mean the `node.json` leaked: AzCtl approves neither without the console
    check, and rotates the `fleet` token in the next endpoints document (4.1).
- **Burn-in runs after approval**, per disk (2.14):
  - AzCtl notifies when a disk passes or fails: a desktop notification, a push[^push-notification] to AzCtl on the phone
    (unit S28), and the Servers page;
  - a failed disk stays `out`: swap it and re-run (`azctl disk burnin <serial>`), or leave it out;
  - "skip burn-in" per disk or per server gives the quick check instead (2.14);
  - **rejecting** a pending server (`azctl server reject <id>`): its join code is spent, AzCtl never offers it again,
    and the node prints "rejected" on its console and powers its disks down.
- **Two kinds of approval, kept separate**:
  - **storage**: the server holds shards;
  - **voter**: the server may join the metadata group's Raft[^raft]. The map lists the servers allowed to vote
    (`meta_eligible`) and how many voters there are; the group picks its voters among them (2.4). Eligibility is
    approved explicitly and rarely: three or five servers in different datacenters.
- **What the map key signs, and what changes on its own**:
  - only the map key changes **membership**: servers, the eligible voters, datacenters, the placement rule, retirement;
  - **disk states** of approved servers (in, out, draining, failed) and **which eligible servers vote** change
    automatically through the metadata group (Raft-committed, signed by the voters), so repair never waits for the
    operator.
- **A hard reset of a node** (reinstalled, new boot disk, lost key): the node comes back with a new key and asks to join
  like a new server, with a new join code. The operator approves it with `azctl server approve <new> --replaces <old>`,
  which takes over the old server's place and roles in one map version. AzCtl then asks whether to adopt the data disks
  (their shards are checked against the map) or wipe them; adopted disks skip burn-in.
- **AzCtl reads the map directly from `ctl`**, where it writes every version it signs. It checks the signature chain and
  overlays the current disk states from the metadata group.
- **Still the operator's job**: releases (signed on the owner's machine, approved on the phone), membership changes,
  join codes, approvals.

**From source to a running node**, end to end (the details are §2.20 and `iso/docs/RELEASES.md`):

```sh
# 1. CI builds the unsigned image for a tag; the owner's machine reproduces and signs it (Touch ID)
azctl release prepare v1.4.0
azctl release import v1.4.0          # downloads CI's image
azctl release reproduce v1.4.0       # builds the same bytes locally, compares
azctl release sign v1.4.0            # signs the manifest with the release key
azctl release upload v1.4.0          # into the rel database
azctl release media v1.4.0 --format iso --out azlin-v1.4.0-x86.iso

# 2. node.json with a join code for the new server, as a kernel-line parameter
azctl server join-code --profile t640-x86-v4-xfs12disk --dc fra2 --expires 14d --kernel-line > kernel.txt
#    azlin.node=eJyrVipTsjKs... (node.json, compressed and base64url-encoded)
#    (or --file for the AZLINESP volume, or --user-data for a provider's metadata service)

# 3. Boot: mount the ISO in the provider's console (or write it to a USB stick), paste the kernel line at the boot
#    menu, and start the server. The console shows its status line:
#    2026-11-07T09:10:02Z azlin eu1 node 8b20d417 dc fra2 pending approval, check 4K7Q-9MZ2 | ...

# 4. Approve at once: compare the check code (or scan its QR code), Touch ID. Burn-in follows per disk.
azctl server list --pending           # shows the key, the check code, the inventory
azctl server approve 8b20d417 --role storage
```

**Configuring a node.** No shell, no SSH[^ssh], and no config file edited on the server:

1. **The image** is the same signed bytes on every server: one image per architecture carrying every hardware profile.
2. **`node.json`** is the only thing given from outside, at first boot:

   ```json
   {
     "v": 1,
     "join_code": "azlin-join-v1:...",
     "net": [{ "iface": "eth0", "addr": "203.0.113.7/24", "gw": "203.0.113.1" }],
     "dns": ["9.9.9.9", "1.1.1.1"]
   }
   ```

   `net`, `dns` and `port_map` are optional: without them the node uses DHCP (Dynamic Host Configuration
   Protocol)[^dhcp], the defaults, and no port mapping[^port-mapping], respectively.

   **Behind a home router** (`"port_map": true`, for self-hosted nodes; off by default):
   - The node asks the router to forward its UDP (User Datagram Protocol)[^udp] port through PCP (Port Control Protocol)
     or NAT-PMP (NAT Port Mapping Protocol), both UDP to the gateway, using n0's `portmapper` crate[^crate] from the
     iroh project (check the crate name, and that UPnP can be switched off in it).
   - UPnP (Universal Plug and Play)[^upnp] stays off, because its control requests are HTTP over TCP, and the node's
     only outbound TCP goes to the control databases (3.1).
   - The router's answer names the public address and port, and the node puts them into its connection string.
   - The mapping is renewed on a fixed tick before it expires (1.4 rule 7). A router that refuses shows
     `port map refused` in the status line, and AzCtl's guided port forward remains the fallback.
   - nftables[^nftables] allows UDP from the node to its gateway's port 5351 (PCP and NAT-PMP) only while `port_map` is
     on.

   The node looks for `node.json` in this order, first found wins:
   - **the kernel command line**[^kernel-command-line] (the preferred place), below;
   - **a provider's metadata service**[^instance-metadata-service] on the link-local address, as a typed list of known
     shapes, tried at boot:
     - `ec2`: `http://169.254.169.254/latest/user-data`;
     - `hetzner_cloud`: `http://169.254.169.254/hetzner/v1/userdata`;
     - `openstack`: `http://169.254.169.254/openstack/latest/user_data`;
     - `gcp` and `azure`, which need their metadata header;
   - a volume labelled `AZLINESP`: a small partition on a USB stick (AzCtl writes one for home servers, 2.21), the boot
     disk's EFI (Extensible Firmware Interface) partition[^efi-system-partition], or iDRAC virtual media[^ipmi];
   - QEMU's `fw_cfg` (tests)[^qemu].

   The join code is used up at approval.

   **The kernel command line** is the line the boot loader hands to the kernel:
   - `azlin.node=<node.json, compressed and base64url-encoded>`[^base64url] carries the whole file. `node.json` is a few
     hundred bytes, under 1 KB encoded (est.); the line holds 2 KB on x86 and arm64[^cpu-architectures] (check).
   - `azlin.ip=`, `azlin.gw=` and `azlin.dns=` override the network fields, for typing a static address at a console.
   - Where it is set: at the ISO[^iso-image]'s boot menu (press `e`, paste, boot) through a remote console (iDRAC, iLO,
     a provider's KVM (keyboard, video, mouse)[^kvm-console], with their "paste text" or virtual keyboard); in an
     iPXE[^ipxe] script for network boot; by our own PXE (Preboot Execution Environment) server in a
     colocation[^colocation] rack.
   - **No URL**: `node.json` is never fetched from a URL of ours, because a URL leaks through logs and history while
     its join code is unused.
   - Everything on the line is readable by every process on the node and may show in a provider's boot logs. The
     provider can read the server's memory and disks anyway; what matters is that the line carries no token that grants
     anything: the join code and the `fleet` token. The tokens for `ctl`, `rel`, `tele` and `bulk` arrive only after
     approval (see "At approval", above).
   - Where a provider has a metadata service (Hetzner Cloud, EC2), its user-data[^user-data] is simpler.
   - **Without any `node.json`** the node shows its status line and its disks with "No node.json: in AzCtl, Add server",
     and looks again every few seconds.
   - **A join through a running node** over `azlin/1` is not built. It stays a fallback in case pasting `node.json`
     proves cumbersome in practice (open question).
3. **After approval**, the node takes its configuration from the signed map, the signed endpoints document (4.2) and
   `node_config` rows in `ctl`, each **signed by AzCtl's operator key**. The node checks every signature, so a database
   compromise cannot reconfigure a node. Releases (`desired_release`) are signed in any case.
4. **Changes**: AzCtl writes a signed row, and nodes pick it up on their next read; urgent ones go over the admin port
   on `wg0`.

**The status line.** The node prints one line on its console (the provider's web console, serial, or a screen) **at boot
and whenever something in it changes**, each with a timestamp:

```text
2026-11-07T10:42:13Z azlin eu1 node 3f9a2c1e dc fra2 approved storage+voter epoch 42 release 2026.11.3 | ctl ok rel ok fleet ok tele ok bulk ok | disks 12/12 | connect azlin://203.0.113.7:12611/pk-5xq7k...m2a?map=h-9d3f...71c
2026-11-07T09:10:02Z azlin eu1 node 8b20d417 dc fra2 pending approval, check 4K7Q-9MZ2, join request sent | databases after approval | disks 12/12 | connect azlin://198.51.100.4:12611/pk-q2w8n...k7d?map=h-9d3f...71c
```

- **The connection string** `azlin://<ip>:<port>/<node public key>?map=<root key hash>` is everything a client needs to
  reach this node directly (2.3). It contains:
  - **the node's address**: as its interfaces see it, or the public address its router reported (`port_map`, above);
    behind any other NAT (network address translation)[^nat] the operator substitutes the public one;
  - **the UDP port**: 12611;
  - **the full Ed25519 public key**[^ed25519] (52 characters of base32[^base32]), because the gate MAC (message
    authentication code)[^mac] is computed from the key itself;
  - **the hash of the cluster's root key** (the anchor, see the join code above).
- **It shows nothing secret**: no token, no join code, no other node's address, no customer data. The check code is
  derived from the node's public key.
- **Security**: the console is visible only to whoever controls the provider account or the hardware, who can already
  reimage the server. The string lets its holder pass the gate. Nothing in the line is sent to the network; strangers
  still get no answer at all.
- The same facts are in `azctl ping` and in `tele`.

### 2.3 Discovery and first contact

**A node is reachable only by someone who already knows three things**: its IP address, its UDP (User Datagram
Protocol)[^udp] port (default **12611**) and its public key, from which the gate MAC (message authentication code)[^mac]
is computed (3.5). Without all three, every packet is dropped silently, and a port scanner[^port-scanner] sees nothing.
- `storage.azlin.io` is only a **convenience** that bundles those three for the seeds. Remove the records, and the
  cluster is still fully usable by anyone holding a profile (invite, MDM (mobile device management)[^mdm], cached map),
  and still undiscoverable.
- Outgoing connections a node makes (3.1: only to the control-plane[^control-plane] databases) do not make it
  discoverable. There is no listener, and the firewall accepts only replies to its own connections.
- **`ping`** is a verb of the protocol (0x00), gated like everything else, with two levels:
  - **without operator credentials** it answers only "alive" and a load hint, and for a known caller the signed time
    (2.5);
  - **with an operator credential** it adds the node id, map epoch[^epoch], release, uptime, health summary, and the
    last committed metadata entry's index and time, from which the prober judges the cluster from outside (4.1).

  Further points:
  - **A whole cluster**: `azctl ping storage.azlin.io` pings **every server** of the cluster once and shows which
    answered. That is the cluster health check. AzCtl reads the map directly from `ctl` and checks its
    signatures[^digital-signature] (2.2).
  - **One node**: `azctl ping azlin://<ip>:12611/<key>` (the string from the status line, 2.2) or
    `azctl ping <ip> -p 12611 -k <key>` reaches one node. `--all` then pings every server in the map that node returns.
  - **A stranger, and whoever comes only with a link,** gets the seeds from a node and never the full map. The devices
    and apps of an account get the map, and so does the operator (see "The full map" below).
  - **The apps** use it to measure the round-trip time (RTT) for mode (b).

**Choosing the storage in the apps.** AzDrive's "buy storage" screen, and every app's sign-in, starts with **where the
storage is**:
- **`storage.azlin.io`** (the default): the built-in Azlin profile;
- **a connection string**, `azlin://<ip>:<port>/<node key>?map=<root key hash>`, pasted or scanned as a QR code;
- **an invite or an MDM profile**, which carry the same plus the account to join.

The app then fetches the prices from that storage (`price_list`, signed) and shows them below.
- **Trust**: the node key and the root key hash in the string make the first contact checkable. The client
  pins[^certificate-pinning] both as the profile's anchors, exactly like the built-in profile's compiled-in ones.
- **The string is a starting point, not the cluster**: after the first contact the client caches the signed map with
  every node's address, so the one node in the string may later change or go away.
- **What the screen shows follows the cluster's signup policy** (2.4): plans with prices (`paid`), the same plans at
  zero (`free`), or "this storage is invite-only: ask its operator" (`invite`). On phones only Azlin's own storage shows
  plans to buy (2.4).
- **Against phishing**: the app always shows which storage it is connected to. For anything other than the built-in
  Azlin profile it shows the root key's fingerprint[^key-fingerprint] and the operator's name from the signed map, and
  asks once before the first payment or upload.

- **`storage.azlin.io` has TXT records[^txt-record] only, no A or AAAA records[^dns]**. There is one TXT record per
  seed, in our own format, two or three seeds in different sites once there are sites:
  `azlin1 s=<ip>:<port> k=<node public key, base32>`[^base32]. Several records may exist; the client library reads them
  all and ignores records it does not recognise.
- The key lets the client compute the first-packet gate MAC (section 3.5), so even the seeds stay silent to anyone
  without it.
- **A fallback name** at a second registrar[^domain-registrar] and DNS (Domain Name System) provider is compiled into
  the client, which also keeps its cached map and node addresses.
- **First contact**: a stranger's `map_get` returns the seed list signed with the map key. The client verifies it, and
  the node's own key, against its anchors **before it sends any token or claim**. Otherwise a spoofed resolver could
  take a signup claim or the signature of a new device. The list is made from the map and signed together with it
  (`libs/cluster-map/src/seeds.rs`): who runs the cluster, and the key and the addresses of each seed. It names its map, so a client
  that has seen map 7 takes no list of map 6.
- **The full map goes only to the devices and apps of an account, and to the operator.** A stranger gets the seeds. So
  does whoever comes only with a link, although a link gives a credential too: a link can be passed on to anybody. He
  reads the file through a seed, which fetches its parts from the other servers, so he needs no other address. A paying
  attacker still learns the map; nothing in section 3 relies on it being secret.
- **Who a node is.** The key of the TLS connection (a raw public key[^raw-public-key-tls]) proves nothing. The node proves
  itself on its first stream[^quic] with a signature of suite 3 over the connection's exporter, a value that only the two
  ends of this connection know. Before this proof was checked against the id from the map or from the `azlin://` text, the
  device sends nothing about itself. No CA (certificate authority)[^certificate-authority], no ACME (Automatic
  Certificate Management Environment)[^acme], no per-node DNS names.
- **Profiles and anchors**: anchors are per profile. "Azlin" is the built-in profile with compiled-in anchors. A
  self-hosted cluster's anchors arrive with an invite, an MDM profile or the workspace pin (section 8.4), never from DNS
  alone. Profiles never share keys, connections or resumption tickets[^resumption-ticket].
  - A cluster's anchor is its **root key**: Azlin's offline root, or the root `azctl cluster create` makes for a
    self-hosted cluster and keeps only in its recovery kit (2.19). The root vouches for each map-key generation, so a
    lost map key is replaced without new connection strings, invites or profiles.

### 2.4 The metadata group and the session plane

A cluster starts with one metadata group. It holds `meta.db`, one SQLite[^sqlite] file with the object index (objects,
versions, retention, the CAS (compare-and-swap) registers[^cas]) and the registry (section 5.3), so one
transaction[^database-transaction] covers each applied batch. The work is split into two planes:

- **The session plane** (in the metadata group) covers:
  - refresh: a device signs with its key and gets a short-lived credential. There is no refresh token that changes with
    each use: one lost answer would lock the device out;
  - the map, the seeds, the node list and **prices** (the `price_list` verb returns the signed[^digital-signature] price
    ladder from `ctl`);
  - lockdown, revocation, devices and recovery requests;
  - member assertions, and link and request resolution.
- **The account plane** (the apps' shop screen and the payments service) covers:
  - signup, checkout, payment webhooks[^webhook] and refunds;
  - blind period-token issuance[^blind-signature];
  - cash-by-post codes, tax and the capacity gate;
  - entitlements[^entitlement], signed with the payments key and submitted through the protocol.

- **Accounts map to a metadata group** through a field in the map. A cluster starts with one group; an account moves to
  another group whole (below).
- **Credentials are verifiable on every node**:
  - credentials are signed by the metadata group's credential key. The map names the group's long-lived **identity
    key**, which certifies each credential key, and every credential carries that certificate;
  - each node also checks each connection against its replicated copy of the registry: device active, not revoked,
    `policy_epoch`[^epoch] current, and the space grant backed by a signed entry.

  So a compromised non-voter cannot mint credentials, and a stolen credential stops at revocation. The voters hold the
  identity key and the credential key, both sealed[^sealed-box] to each voter through the Raft[^raft] log. The
  credential key rotates[^key-rotation] every 30 days without a map signature: the identity key certifies the new one.
  - **A new key is tried first.** It is made 7 days before its turn, and it takes over only after every voter has
    checked a signature it made (`azlin-key-probe-v1`). If it does not work, the old key goes on and the status line
    says why.
  - **The previous key** signs nothing from the change on, and its sealed copies are wiped in the same step. What it
    signed counts until its last credential has ended (12 hours, and 30 seconds for clocks).
  - **The numbers of these keys never go back.** Every server with a copy of the registry keeps them outside the
    registry's database: the highest number ever given out, the lowest that may still sign, and the lowest whose
    credentials still count. An example: the database is restored from last week's copy, in which a key is active that
    was revoked since. No voter opens that key, no server lets in what it signed, and the next one gets a number above
    all that were given out. The signed map names the first two for each group, and they never fall from one map to the
    next. A server takes them from the map that first names it and raises them with each entry it follows; they are on
    its disk before the entry counts as applied, and before a snapshot counts as installed. A server without them opens
    no key and lets nobody in. One that an older map named already does not take them from the map again, because the
    map's numbers are behind the log's; the operator is told.
  - **A key is sealed only to a server that may vote by the newest map** (`ClusterMap::eligible()`): a member that was
    not removed and that `meta_eligible` names. An empty `meta_eligible` means that every member may vote. The
    registry's own list of voters does not decide this, because it goes back with the database.
  - **After a restore** the leader writes the anchors of the newest map first, then the list of voters, then it makes a
    new key. While the registry has the anchors of an older map than a server has seen, that server opens no key and
    makes none: the older map can name an identity key that was dropped because it was stolen. Whoever only checks a
    connection does not wait: a node takes the newer anchors of the two, those of its own newest map or those of the
    registry, and a revocation that one of the two knows counts. So a new map without a leader stops no reader.
  - **A certificate alone is not enough.** A node also looks for the key in its copy of the registry: the same number,
    the same key, and in use. A voter that was removed may remember the identity key and certify a key of its own, but it
    cannot write the row.
- **Raft gives the per-request state the four things it needs at once**: linearizable[^linearizability] heads (of two
  devices committing at once, exactly one wins), acknowledged writes that survive a dead server, failover in seconds
  with nobody awake, and metadata that stays inside the cluster (a home cluster has no Turso[^turso]). The map and the
  control data stay out of Raft.
- **How the metadata group's Raft works** (openraft[^openraft]):
  - **Voters**: the map names the servers allowed to vote (`meta_eligible`, signed by the map key) and the number of
    voters (1, 3 or 5). The group picks its voters among the eligible servers, in different datacenters where there are
    several. Every other node is a learner[^learner] or not in the group.
  - **A dead voter is replaced without the operator**: when a voter has been out for an hour (est.), the remaining
    majority promotes an eligible learner through a Raft membership change, which needs only that majority. The operator
    signs nothing; AzCtl reports it.
  - One voter is elected **leader**. Every write (a refresh, a `head_set`, a log append, an object commit) goes to the leader. Any node forwards it there.
  - The leader appends the write to its Raft log and sends it to the other voters. The write counts once a majority has
    stored it (2 of 3, or 3 of 5). Then every voter applies it to its own copy of `meta.db`.
  - **No entry can stop the group.** Every voter applies the same entries, so an entry that trips an
    assertion[^assertion] in apply (1.4 rule 11) would stop every voter, and again at every restart:
    - the leader first applies each batch in a scratch transaction that it rolls back, and appends only what passed. A
      request that fails is refused with `bad_request`; the rest of the batch goes on;
    - a voter that stops three times on the same entry stops retrying, names the entry in its status line and pages
      (`service-lost`, 4.1);
    - a committed entry that cannot be applied is passed over by a signed skip (`azctl meta skip <index>`, the map key,
      Touch ID[^touch-id]). Every voter records it as skipped and goes on.
  - **Time is the leader's stamp, checked.** Purges, lock and hold expiry, session expiry, the escrow wait and the
    Bloom[^bloom-filter] sweep's age check never read a local clock; they use the time the leader stamps into each
    entry:
    - the stamp may not run ahead of the leader's steady clock[^monotonic-clock] since its previous entry, nor past the
      median of the voters' clocks, which travel with their heartbeats[^heartbeat];
    - nodes set their clocks by NTP (Network Time Protocol)[^ntp] from several pools and check them against signed
      Roughtime[^roughtime] answers (UDP (User Datagram Protocol)[^udp]; check the IETF (Internet Engineering Task
      Force) draft and its servers) from at least three independent operators; the time is the median, so no single
      source, and no single compromised operator, can move it. A node whose clock differs from the median by more than
      10 s (est.) uses no clock for decisions and says so. NTS (Network Time Security)[^nts] would need TCP
      (Transmission Control Protocol)[^tcp] for its key exchange, which nodes do not open (3.1);
    - a destructive step that depends on time (a purge, the end of a hold or a lock) runs only once a majority of the
      voters agree its time has passed;
    - **before any mass deletion** (a retention purge, the Bloom sweep, a delete queue larger than usual), the leader
      asks every time source again and compares the answers with the voters' clocks. If they disagree, or the time moved
      by more than an hour since the last check, the deletion waits and pages the operator.
  - If the leader fails, the voters elect a new one within seconds.
  - **Without a majority, read-only**: a side of a network split that holds no majority cannot write, so the cluster
    never forks. Its nodes keep serving reads (files, links, previews) from the state they have and answer writes with
    `retry_after`. A read that would need the leader comes from the newest replica, marked possibly stale; devices
    refuse a head older than one they have seen (5.13), so a stale answer never rolls anything back.
  - **When the majority is gone for good** (two of three datacenters lost), Raft cannot recover by itself, because
    replacing voters needs the majority that is gone. Only the operator knows the others are gone; survivors that took
    over on their own could fork the metadata. So `azctl meta recover` (break glass[^break-glass]) shows the last
    heartbeats and the provider's status, and after confirming, the operator signs with Touch ID: "this surviving voter
    is now the whole group". The survivor continues as a one-voter group, writes again and promotes new voters as usual;
    a restore epoch tells devices to send again anything committed after its last entry (V3).
  - **At the start** one server is one voter, its own majority, so it writes (stage 0, once its off-site copy works,
    2.17). A second server joins as a learner, because with two voters every write would need both. The group grows to
    three voters as soon as the map names three servers that may vote, also when they stand in one datacenter (stage 1, 2.17):
    three in one place already survive the loss of one. Five vote only when the operator says so (`azctl map voters 5`).
  - **A server votes only when it is there.** The leader asks a new voter whether it answers, then sends it the log, and gives it
    its vote once it holds an entry that was written after it was asked. Until then the voters stay as they are, so no write waits
    for a server that is still being installed.
  - Snapshots[^snapshot] of `meta.db` cut the log short; they go into the off-site copy.
  - Non-voters read the registry from a voter, and cache it for the per-connection checks.
  - **Transport**: inside the WireGuard[^wireguard] tunnel `wg0`, as framed remote procedure calls (RPC)[^rpc] over TCP
    in the control traffic class; WireGuard authenticates and encrypts (3.6).
- **Capacity and growth**:
  - **Batching** (1.4 rule 8): the leader gathers requests for up to 2 ms or 1,000 requests (est.), appends them as one
    Raft entry with one log `fsync`[^fsync], and every voter applies the batch in one SQLite transaction. The leader
    fills each batch round robin[^round-robin] over accounts, so one account's 20,000-file commit does not delay
    another's refresh.
  - **What one group carries** (est.): 100,000 devices, 10 % syncing at once, one commit every 30 s each, is about 1,000
    requests a second (session, `pack_commit`, `head_set`), plus about 2 refreshes a second (12 h credentials) and tens
    of appends. A batched log on a server solid-state drive (SSD) with power-loss protection[^power-loss-protection],
    applied in batches, should carry over 10,000 a second: about 10x headroom. The stage-0 server measures it (12);
    AzCtl's capacity page shows each group's measured peak against its measured capacity.
  - **Reads go to any replica where that is safe.** Object rows and their stripe lists never change after their commit
    (a new version is a new row), so any voter or learner that has applied the commit answers `object_get` and
    `object_locate`. A replica that has not applied it yet answers `lagging`, and the client asks the leader. `head_get`
    may come from any replica too: the same device rule (above, 5.13) makes a stale answer cost a retry, never a
    rollback. Only writes go to the leader: sessions, commits, `head_set`, refresh, appends, team-log entries.
  - **The leader holds no device connections**: `watch` streams end on every node (5.13).
  - **A new voter** installs the newest snapshot, then the log after it. `meta.db` is about 50 GB per PB stored (~200
    bytes per 4 MiB pack) (est.), plus ~200 bytes per repository object and every uncompacted append-log byte (capped
    per account, 2.5); installing it takes minutes at 10 Gbit/s (1.4 rule 12). AzCtl sizes it from the measured object
    and log counts, and the voters' SSDs are forecast (4.3).
  - **Moving an account to another group** (`azctl account move <id> --group <g>`). Every request writes inside one
    account: grants, links and external members are signed entries in the owning account's registry, which other
    accounts verify but never write, and a share that also notifies the recipient is two requests (7.10). So an account
    moves whole, with no transaction across groups:
    1. AzCtl signs a map epoch that marks the account `moving` from group A to group B.
    2. Group A holds the account's writes (`retry_after`), commits a final entry, and exports the account's rows and its
       team-log segment with a hash of the exported state.
    3. Group B imports them and checks the hash.
    4. AzCtl signs the next map epoch with the account in group B. From then on group A answers the account's requests
       with `map_stale`, and it deletes its copy after a week.

    Reads continue throughout; writes pause for the export and import (seconds for a typical account (est.)). A move
    that stops halfway resumes from the epoch it reached; until step 4 the account stays in A.
  - **Cluster-wide state stays in the first group** (group 0): the liveness overlay and the disk states (2.11). Each
    group keeps its own delete queue, degraded list and orphaned sessions for its own stripes; disks consume the queues
    of every group, and the weekly Bloom sweep takes the union of every group's filter (2.16).
  - **When to add a group**: when a group's measured peak passes a third of its measured capacity, AzCtl's capacity page
    says so. A new group needs three or five voters with SSDs, named in the map.
- **Raft is not Byzantine-tolerant**[^byzantine]: a malicious voter can destroy metadata. Voters are chosen by the
  operator.
- **Entitlements come in signed**: the payments service (or the cluster itself for `free` signup, or AzCtl for `invite`)
  submits `azlin-entitlement-v3` to the account's metadata group through the protocol. The group verifies the payments
  key and applies it to `reg_account`.
- **Failure behaviour**:
  - payments down: new payments wait to be confirmed; every existing device keeps working;
  - metadata group down: no refresh; credentials last their lifetime (12 h, 1 h for business); the prober pages
    `service-lost` (4.1);
  - Turso down: nodes serve from cache, where signed items (the map, the endpoints document, `node_config`, prices)
    never expire; only a newer signed epoch replaces them. Refresh never touches Turso. `ctl` unreachable for 6 hours
    (est.) pages `service-lost`.
- **There is no shop server.** The client-facing half is the metadata group:
  - **prices** come from `storage.azlin.io` through a seed (`price_list`, signed, readable before sign-in);
  - **the shop is a screen in the apps** (AzDrive, AzWorkspace): choose a plan, then the payment provider's own hosted
    checkout[^hosted-checkout] opens in the app's webview[^webview];
  - **on phones the stores sell** (App Store guideline 3.1.1, Google Play's billing rules): Azlin's storage is bought
    through StoreKit or Play Billing[^in-app-purchase], or by a link out where a store's programme allows it (check per
    country). The payments service verifies the store's signed transaction and signs the entitlement as for any
    provider. For any other cluster the phone apps show no purchase screen, as a free companion app may (guideline
    3.1.3(f));
  - **the payments service** runs natively on its own small machine, never on a storage node. It holds the provider API
    secrets, the issuer keys (blind period tokens) and the payments key. The payments key is backed up like the release
    key, as 2-of-3 shares[^shamir-secret-sharing] (2.19), so a lost payments machine needs no new key in the map. It
    serves `pay.azlin.io`, the only HTTPS endpoint of the storage business:
    - the providers' return pages after paying;
    - the card-fields page;
    - the providers' webhooks.

    It then signs the entitlement and submits it over the protocol. Polling the providers' APIs remains a fallback when
    webhooks are late.
- **Signup policy**: every cluster says how accounts are made. It is a field of the signed map (2.11), so each server of
  the metadata group checks it by itself, and `price_list` returns it. The first entry of a new account finds its row in
  one of three ways, or it is refused:
  - **`paid`**: anyone holding the connection string can create an account, by paying. The payments service signs the
    entitlement for the number of the account, and `entitlement_put` makes the row. The number is a hash over the key of
    the first device, so nobody else can open it.
  - **`free`**: anyone holding the connection string can create an account. The map says of which kind and size. There
    is no entitlement: the metadata group makes the row in the step in which it takes the first entry.
  - **`invite`**: only holders of an invite can create an account; an invite is made in AzCtl, or by a workspace admin
    within the quota the operator gave that workspace. AzCtl signs the entitlement in advance, with the payments key from
    the Keychain[^keychain], for whoever shows a secret first, and brings it with `entitlement_put`. The invitation has
    only the secret, 32 bytes. It opens one account and no second one.

  Zero prices alone would be `free`: open to anyone who has the string. So the policy is explicit, and `invite` is the
  default for a new self-hosted cluster.
  - `free` signups are limited per account (the free plan's quota), by the capacity gate (4.3), by a rate limit in
    memory, and by a small proof of work[^proof-of-work] per signup against mass account creation.
  - A cluster without a payments service needs no `pay.azlin.io`. Its rollout is "order servers, boot the
    ISO[^iso-image], paste the join code, approve, set the DNS (Domain Name System)[^dns] TXT[^txt-record] records".

### 2.5 The protocol: `azlin/1` over QUIC (the only binding)

- **One operation per bidirectional QUIC stream**[^quic]: a small binary header, then the raw body. There is no HTTP, no
  HPACK[^hpack] and no second flow-control layer[^flow-control].
- **Framing**:
  - A request is `u16 verb | u16 flags | u32 header length | header (deterministic CBOR) | body`[^cbor].
  - A response is `u16 status | u32 header length | header | body`.
  - There is one flag, 0-RTT allowed[^0-rtt] (bit 1). Every other bit is refused with `bad_request`.
  - The flag is off for now. Data in 0-RTT goes out before the node has proven who it is (2.3), so a node answers
    `bad_request` to it until a resumed connection has a proof of its own.
- **Extension**: a header with a key that its verb does not have is refused with `bad_request`; nothing is skipped. A
  side sends a new field only after both sides named its feature in `hello`. `hello` returns `features` (`delta`,
  `teams`, `links.v2`, `lock`, `sso`, `watch.stream`, `p2p`, ...) and `limits`. The fields of every verb and of every
  refusal are the types of the crate `libs/wire`. Signed documents (below) keep their key 0 (`crit`), which lists the
  keys that a reader must understand: they are read years later by programs that never said `hello` to their writer.
- **Encrypted data only** (for the protocol's future library bindings):
  - **The transport has no unencrypted mode**: QUIC always encrypts, so there is nothing to switch off.
  - **The content is the client library's job.** Bindings for other languages wrap the Rust client library and expose
    only "store this file" and "read this file". No raw-upload call exists, so a binding cannot skip encryption.
  - **Nodes check what they can.** Every pack must have the AZP2 header (magic number, version, class, sizes). The node
    also tests a few kilobytes of each new pack for randomness: real ciphertext[^ciphertext] is indistinguishable from
    random bytes, while plaintext compresses. A pack that fails is refused with `not_sealed`.
  - The check catches mistakes, not malice: a determined client can still store weakly encrypted data. That can only
    ever hurt its own account.
- **Idempotent by construction**: a shard is named by (pack id, position) and verified by its BLAKE3 hash[^blake3], so a
  repeated write is harmless. That is what makes 0-RTT safe for shard writes.
- **Interim**: today's S3[^s3]-over-iroh[^iroh] path (HTTP/1.1 per stream into `s3s`[^s3s]) stays as the client path
  until `azlin/1` lands. Then `s3s` and every S3 and HTTP surface are deleted from the node.

**Verbs** (the only verb table; numbers per range). There are eight ranges:
- **0x00 session**: `hello`, `ping`, `map_get`, `price_list`, `session_refresh`, `watch`, `device_enroll_begin`,
  `device_remove`, `member_assert`, `push_register`, `node_order`, `restore_get`. "Lock everything but this device" is a
  `device_remove` whose signed entry says `AllBut` (5.9).
  - **`node_order`** brings a server an order of its operator, signed by a map key that may sign orders. It counts for one
    desk of one server (the storage, or the small program that sets the firewall and the network) and once. Everybody
    may bring one, so the server reads at most 64 KiB, the order, and checks it before it reads the file behind it. The
    server tells a random salt, and the operator's program works out the number of the desk from the server's key in the
    signed map, the desk and the salt. So no server can pass for another one.
  - **`restore_get`** reads the signed record of a restore of the whole storage, the newest one or the one with a number,
    without naming a space. Example: the storage was set back to a copy in March. Whoever opens an account in April has
    to write the number of that restore into the first entry, and has no space yet in which `object_get` could show it.
    Everybody may ask. A member also gets the row of the team log of the account; a stranger gets no row. Whoever reads
    in a space asks with its number for the row of another account that has the space or has a guest in it. Example:
    after the restore Anna's device has to know which keys of Carol, a guest from another company, are from before.
- **0x01 data**: `pack_put` (mode b), `shard_put` (modes a and c), `shard_forward` (mode c), `pack_commit`, `object_get`
  (ranged), `object_locate` (direct shard reads), `object_delete`, `pack_cancel`, `object_list`,
  `object_restore`.
  - **`pack_put`** says which class of object the pack will be: a pack of files, an object of the repository or a drop.
    A full account can still record a deletion and tidy up, because the node takes objects of the repository and packs
    of records beyond the quota: 64 MiB or 1/4096 of the plan, whichever is more, for all devices together. It refuses a file before the body comes. A `pack_commit` with a name of another class is refused.
  - **`pack_cancel`**: uploads, deletes and copies can be cancelled at any time; unfinished data becomes garbage at once
    and is never visible.
  - **`object_list`**: the objects of a space, a part of the list at a time. With it a device finds the packs that a
    broken upload left, and builds a lost chunk index again. It also shows the deleted ones, until when they are kept,
    and what still needs an object. The files that came in through requests are for whoever may change the space, in
    this list as in `inbox_list`, and so are their bytes: everybody else reads a file after it was taken in.
  - **`object_restore`** brings deleted objects back as long as they are kept (5.8). Whoever may delete may do it.
- **0x02 space**: `head_get`, `head_set`, `head_list`, `restore_as_of`, `space_key_get`, `space_create`,
  `space_key_rotate`, `log_append`, `log_get`, `retention_set`, `space_chain_get`, `space_history_set`, `keys_add`,
  `space_list`.
  - `head_get` names beside the head the newest restore whose signed record has a row for this space, 0 when there is
    none, also for a space without a head. The number counts for the space: one that was made after a restore stands in
    no record, so it says 0. The device believes a higher number only with the record, which it reads with `object_get`.
  - `restore_as_of` is the operator's alone. Its body is the signed record of the restore, with one row: the last entry of
    the log of this space. The list of the members has no row, so nobody who was removed is a member again. The node
    checks the record against the former head that the question names, before it changes anything. The same record a second
    time moves nothing and gets the first answer; this is also how a new map key signs an old restore again.
  - A large space is set back in steps of 500 objects. Everybody sees the old state until the last step, which writes the
    new head. While the steps go on, a new head gets `retry_after`. A restore that stops in the middle changes no file: a
    minute later there are new heads again, and what was prepared is taken back.
  - `space_chain_get` returns the entries of the space's own chain and its signed head (5.9). It is a verb apart from
    `team_log_get`, because others may ask it: a guest or an app sees the chain of its space and never the team log.
  - `log_get` also gives back what the author of a key said beside it: how far each log of the space went (5.13), and how
    far he had read in the team log of each guest's account. Example: Carol leaves her company. A device in the space
    sees that the newest key was made before that, and makes the next one. Without the list it would have to guess, and
    would make a new key each time or none at all.
  - `space_history_set` says whether somebody who joins gets the older keys (5.4). It is no part of `space_key_rotate`:
    an app may be allowed to change the key of a space, and nothing else about it.
  - `keys_add` leaves wraps of keys that are there already, without an entry. Example: a group gets a new key while the
    key of one member is due. An hour later her phone makes her new key, and then any member of the group leaves her a
    wrap. A wrap that is there stays. Who has none yet says `space_key_get`. Older keys of a person or a
    space can be sealed to the newest one again, by an own device or a manager. A bad wrap of an old key therefore costs
    nobody the past. The one to whom a wrap is sealed can call it damaged. The node takes nothing away for it: it
    notes the word, names the person as one who misses the key, and lets a wrap of another device take the place. A wrap
    to a group is replaced only by a manager of the space, and the key of a group in another group only by an admin.
  - `space_list` names the spaces in which somebody has a role now, also those of other accounts. Example: Anna loses her
    only laptop and comes back with the printed code. She has her account and her key again, and learns here which
    spaces are hers. It is the word of a server: the device reads the list of the members of each space and goes by that.
    A server that cannot read its rows says `retry_after` and never gives an empty list, because a program would take
    that for "she has no files". For owners and admins of an account it also lists the account's spaces that have no
    manager, and those that would have none without one person. Example: Bob leaves the company. Before the admin takes
    him out, she sees that only he manages the space with the contracts, and makes Carla its manager. Each space says
    whether anybody else is in it: one that only Bob could open stays closed after he has gone, so he shares it first.
    A company can have 200,000 spaces and Bob a role in 3 of them. So a server stops after some thousand and says up to
    which number it has looked, also when it has found none; only `End` says that the list is complete.
- **0x03 sharing**: `link_create`, `link_update`, `link_revoke`, `link_list`, `link_resolve`, `link_login`, `grant_set`,
  `grant_revoke`, `request_create`, `request_upload`, `request_revoke`, `inbox_list`.
- **0x04 team**: `team_log_append`, `team_log_get`, `entitlement_put`, `member_get`.
- **0x05 durability**: `object_verify`, `lock_set`, `lock_get`, `hold_set`.
- **0x06**: reserved.
- **0x07 region**: `replicate_stream`, `replica_status`, `space_promote`.

(full table: tables.md, 2.5 verbs)

**Who may ask which message.** Every message has exactly one right, in a `match` over all messages without a default. A
new message does not compile before it has one. There is no "other" and no "none needed": what strangers may ask says
`Anybody`. There are fifteen rights:
- **`Anybody`**: also somebody without a credential.
- **`Own`**: a device or an app, and only about itself, its own person and its spaces. Never a link.
- **`Member`**: a device of an active member, about the account. No app and no guest: neither sees the team log.
- **`Read`**: whoever reads in this space: viewer, editor, manager, or an app with that permission.
- **`Open`**: `Read`, or a link whose record names exactly this object.
- **`Change`**: whoever reads and writes in this space: editor, manager, or an app with both permissions.
- **`Append`**: `Change`, or a link for its own comment log.
- **`Drop`**: whoever may send files to a file request (5.12). An uploader of the space gets the key of the request with
  `space_key_get`, with the proof that a manager made it, and `request_upload` is the only message with which he sends.
- **`Manage`**: a manager of the space, or an app with that permission.
- **`Signed`**: a known caller brings it, and the signature in the body decides: for the team log by the table of who
  may sign (5.9), for a space by the table of its own list.
- **`OwnUpload`**: whoever began this upload, with the same device.
- **`OtherNode`**: a server of this cluster, by its key in the signed map.
- **`Service`**: whoever brings a paper that a payments key or a map key of the operator has signed. The paper proves
  itself, so who brings it needs no credential: the app that has just paid may do it. The node checks the signature
  before it asks the metadata group, and the group checks it again.
- **`Joining`**: somebody without a credential who names an open invitation, or the number of a new account that is
  paid, invited or free and has no first entry yet. Both are looked up before the body is read.
- **`Recovering`**: whoever has proven a way back into an account (7.5). It holds for ten minutes, and only for reading
  the team log and for the orders of a recovery. No files, no grants.

Owners and admins of the account may read the member list and the log of orders of every space (5.8), because they sign
holds and removals there. They get no key and no file by it.

The node looks the right up before it reads the body, and again for every question on a connection that is already open;
a `watch` is asked again before each piece of news. What a message may do in the store hangs on the value that this
check gives out: the one for `Read` has no call that writes. So no message reaches the store without the check, and none
can do more than its right.
- **The right and the answer come from the same state of the registry.** A server that is cut off shows somebody at most
  what he could read when it was cut off, and nothing newer. A credential names the place in the team log at which it
  was given out, and a server that has not read that far answers `lagging`.
- **The leader hears who asks.** A change goes to the leader with its author, his right and the places at which the
  right was looked up. When a newer entry took the right away, the leader refuses. Example: Bob is taken out and writes
  in the same second over another server.
- **Four answers that mean four things:** `not_found` for whoever never had a right in this space; `forbidden` for a
  smaller right; `forbidden` with "ended" for a right that ended, and the signed proof with it; `lagging` when this
  server has not read far enough.

(full table: tables.md, 2.5 rights)

**What a program takes from an answer.** An answer is what a server says. A program acts on it only as far as a
signature backs it:
- **Taking away needs proof.** "You were removed" and "erase this computer" come with the signed entry that says so, the
  entries of its signer back to the first one of the account, and the signed head. Without them the device stops talking
  to this server and keeps everything.
- **"Saved" means enough receipts.** `pack_commit` brings a signed receipt from every server that holds a part. The
  signed map says how many are enough. Only then a program frees space, deletes a mail at the old provider or deletes
  the packs that it has packed anew.
- **"Confirmed" says where the pieces are.** The answers of `pack_commit`, `head_set` and `request_upload` have the field
  `pieces`: `Home` (all of them lie where the map puts them) or `NotHome` (the last ones are still being sent, or a server
  is away and the others hold more than their share until the repair, 2.12). Both say how many servers may be lost at
  this moment without losing the data: none, one, two or three. A program that wants to keep its own copy longer asks
  again: the same write once more, or `object_verify`, whose answer `Whole` has the same field. The field is what a server
  says and no proof; for a pack the signed receipts name the parts that each server holds, and the program believes the
  worse of the two.
- **The same piece may lie on more than one server.** Receipts and the answer of `object_locate` may name it more than
  once, each time with another server. What counts is how many different pieces are left.
- **No room while a server is away** is a `retry_after` with a reason of its own. Nothing was confirmed, and the account
  is not full.
- **"There is nothing yet"** counts only together with a freshly signed head that says "never" (5.9).
- **A signed time.** A device draws 32 random bytes and sends them with `ping`. The answer brings a time, signed by the
  metadata group over a hash tree that contains these bytes, so no older answer fits; one signature serves all who ask
  at the same moment. From then on the device counts with a clock that only runs forward. "At most 10 minutes old" and
  the end of every wait (5.9, 7.5) are compared with this time and not with the clock on the wall. Without it the device
  says "cannot tell yet whether this is the newest".
- **The leader's time of an entry is checked, not believed.** No entry of a signed list lies after the time of the
  signed head over it, and none more than ten minutes after the signed time. Otherwise the reader takes nothing of the
  answer. So a wrong time ends no wait early.
- **Every write can be sent twice.** Whoever asks draws the id, or the entry names the one before it. The second time
  the answer is "it is there already" with the same values. So a lost answer never makes a second link or a second
  message.
- **An object never changes.** Other bytes under a name that exists are refused. No message overwrites, so no
  lease[^lease] is needed for tidying up or for derived data.
- **A signed paper with a number** is remembered with its hash. Two papers with one number are refused and shown.

**Status codes**, each with one class (1.4 rule 10):
- **fatal**: the client shows the problem and does not repeat the request. For `not_found`, `forbidden` and
  `unsupported_verb` it shows the problem. `bad_request` and `not_sealed` mean a bug, and the client reports them as
  one. After `revoked` the client stops and signs in again. After `quota_exceeded` or `locked` it shows the plan or the
  lock. After `client_too_old` it asks for the update.
- **retry**: the client repeats the request at once, after the fix that the code names. After `conflict` (a
  compare-and-swap (CAS)[^cas] lost to another device) it re-reads the head, merges and tries again. After `map_stale`
  it fetches the newer map epoch that the answer names, then repeats.
- **elsewhere**: the client repeats the request on another node. After `overloaded` it uses one of the alternatives that
  the answer lists. After `lagging` (a replica has not applied the row yet) it asks the leader (2.4).
- **after**: the client repeats the request after the delay that the answer gives. After `retry_after` it waits for that
  delay. After `not_ready` (the cluster takes no account data yet, because its off-site copy is not set up or has failed
  for a day, 2.17) it shows "Storage is being set up".
- `ok` has no class and needs no client action.

(full table: tables.md, 2.5 status codes)

Retries are bounded: five attempts (est.), with jittered backoff[^jittered-backoff]. After the last attempt the error
surfaces; in AzDrive it appears as a per-file problem (6.10 O1). A lost connection or a timeout counts as **elsewhere**:
every write can be sent twice (above).

`retry_after` says why the client waits. Two of its reasons are easy to take for each other. "Too few servers" means that
the group cannot work now, for example because it has no leader: nothing of the question was done. "The node" means that
the node could not read or write what it needed: a write may have landed, and the client looks before it repeats one.
Both speak of this question only: when an earlier attempt got no answer, that one may have landed all the same.

**Limits** (1.4 rule 4): `hello` returns them; the values come from the signed `node_config` and are read at start.
Every default is an estimate (est.). There are eleven limits, each with its own behaviour at the limit:
- **connections per node**: 100,000. At the limit, new handshakes get Retry[^quic-retry], then `overloaded` (3.5).
  The default is replaced by the measured memory per connection (12).
- **connections per device**: 8. At the limit, the extra connection gets `overloaded`.
- **open streams per connection**: 256. At the limit, there is no new stream credit (QUIC flow control).
- **bytes in flight per connection**: the path's bandwidth-delay product[^bdp], at most 64 MiB. At the limit, flow
  control[^flow-control] applies. The window grows to this bound only while a transfer runs (below).
- **open upload sessions per device**: 64. At the limit, the answer is `retry_after`.
- **request header**: 16 KiB. At the limit, the answer is `bad_request`.
- **`log_append` record**: 64 KiB. At the limit, the answer is `bad_request`.
- **uncompacted append-log bytes per account** (they count against its quota): 2 GiB for all its logs, and up to 1 GiB
  for a person who is alone (below). At the limit, the answer is `quota_exceeded`; the account's devices get a notice to
  compact (5.13).
- **`watch` streams per node**: 50,000. At the limit, the answer is `overloaded`; the device goes to its backup home
  node (5.13).
- **spaces in one `watch` subscription**: 20,000. At the limit, the answer is `bad_request`.
- **queued events per watcher**: one per (space, kind). At the limit, events are coalesced; security kinds are never
  dropped (5.13).

(full table: tables.md, 2.5 limits)

**What the people of one account share**: the metadata group counts three things for each person, over all servers and
all spaces of the account. A second device brings no second share, and all visitors of one link count as one person. The
numbers are estimates (est.).
- **The room in the logs**, 2 GiB. Somebody adds a message only while he holds no more than is free afterwards. So a
  person who is alone gets up to 1 GiB, and whoever comes later still finds room.
  - **The shares are equal only for people who write at the same time.** When they come one after the other, the first
    gets up to 1 GiB, the second 512 MiB, the third 256 MiB. Nobody loses what he holds already. The others get more
    room when he tidies up.
  - Whoever is above his share gets `quota_exceeded`, and the answer says that it is his share and not the room of all.
    Tidying up always goes through, also for him: a pack takes the place of the old records and makes the room (5.13).
- **New heads**: 10,000 at once, and after that one every 30 seconds. Whoever is faster gets `retry_after` with the time
  to wait. No head is left out of the history to save room. Otherwise somebody who has overwritten every file could
  write heads until the good state is gone.
- **Spaces**: a person makes 10,000 at most, and all people of an account 100,000. An archived space counts too, because
  the list of its members stays. The answer is `quota_exceeded`, and it says which of the two numbers is reached.

**What limits the number of connections** is noq's[^noq] memory, not the kernel's:
- A node has one UDP socket per core (2.8) and no conntrack[^conntrack] on the QUIC port (3.4). A connection
  therefore has no kernel socket, no file descriptor[^file-descriptor], no port and no kernel table entry.
- The kernel's limits on many connections are TCP's[^tcp]: about 3.4 KB of kernel memory and a file descriptor per
  socket, which fills a 10 GB machine at about 2.5 million sockets (kapteko, *15 million webservers*, 2026). They do
  not apply here, and a userspace TCP stack such as smoltcp[^smoltcp] would buy nothing.
- A QUIC connection in noq is heavier than a kernel socket: keys, congestion state, ACK ranges, connection IDs and
  stream maps, tens of KB (est., 5.13). The cap above comes from measuring it (12), idle and active.
- **Idle connections stay small**:
  - flow-control windows start at 256 KiB (est.), grow toward the bytes-in-flight limit above only while a transfer
    runs, and go back to the start when the connection is idle;
  - each connection gets few connection IDs[^connection-id] (`active_connection_id_limit` 2-4, est.; multipath needs
    one per path);
  - no stream buffers are held while no stream is open;
  - whether noq can change a live connection's windows is to check (quinn's are fixed per connection). If it cannot,
    a small patch, or `watch` on its own small-window connection (a device may hold 8).
- **One budget for all connection buffers of a node**: the bytes received and not yet consumed plus the bytes sent
  and not yet acknowledged, over all connections, 8 GiB (est.).
  - The windows of single connections alone would allow 100,000 × 64 MiB, so many slow readers (L10, 12) would run a
    node out of memory long before the connection cap.
  - At the budget, the windows of idle and slow-reading connections are cut to the start value first; then new
    connections get `overloaded`.
  - It is the node's own budget, set in `node_config` like the limits but not one of them: `hello` does not return it,
    because no client can act on it.

**Signed structures**, each with its own domain string[^domain-string]: `azlin-entitlement-v3`, `azlin-team-log-v1`,
`azlin-space-chain-v2`, `azlin-sso-attest-v1`, `azlin-member-assert-v2`, `azlin-audit-seg-v1`, `azlin-credential-v3`,
`azlin-credential-cert-v1` (the identity key's certificate of a credential key, 2.4), `azlin-key-probe-v1` (2.4),
plus the map, delegation and seed-list formats. `azlin-contract` goes to contract 4 with all of them as CBOR schemas
and golden fixtures[^golden-fixtures].

**What a signature covers**: the domain string, a zero byte and the structure's bytes as they arrived. A signature is a
set of two, Ed25519[^ed25519] and ML-DSA-87[^ml-dsa], and both have to hold. Each of the two also covers the names of
both keys, so neither can be taken out of its set and shown alone or beside another one.
(full table: tables.md, 2.5 signed documents)

### 2.6 Write modes (a), (b), (c)

```mermaid
flowchart TB
  subgraph MA["Mode a: the client codes, 1.5x client bytes"]
    a0["AzDrive encodes 4+2"] --> a1["six nodes"]
  end
  subgraph MB["Mode b: the nearest node codes, 1.0x client bytes"]
    b0["AzDrive"] --> bi["ingest node encodes 4+2"] --> b1["the other five targets"]
  end
  subgraph MC["Mode c: the client splits, a parity node codes, 1.0x"]
    c0["AzDrive splits 4 data shards"] --> c1["four data nodes"]
    c1 -- "forward data shards" --> cp["parity node P1 encodes"]
    cp --> cq["parity node P2"]
  end
```

- **Mode (a)**: the client sends 1.5x client bytes to 6 nodes and does the coding[^erasure-coding] itself. The node
  network interface card (NIC) load is spread by placement. There is no hotspot.
- **Mode (b)**: the client sends 1.0x client bytes to 1 node, which does the coding. That ingest node's NIC carries 1x
  in and 1.5x out. The hotspot is small: each client uses its nearest node.
- **Mode (c)**: the client sends 1.0x client bytes to 4 nodes, and a parity node does the coding. The node NIC load is
  spread, plus 1.25x of internal traffic. There is no hotspot.
- **Mode (b) goes to the nearest node.** Any node can ingest. The client measures the round-trip time (RTT) to the nodes
  in its map and skips any node whose `hello` says that it is loaded.
- **When the uplink is the bottleneck (most homes), (b) and (c) finish in two-thirds of (a)'s time.** Mode (a) wins only
  on fast client lines with busy nodes.
- **The ack rule holds**: a pack is saved at k + 1 fsynced[^fsync] shards (five for 4+2), never at k. In mode (c)
  those are the four data nodes plus the parity node P1 after it has coded and fsynced (2.12).
- **Mode (c) needs a failure-semantics review before it is built**: a data node dies before forwarding (the client still
  holds the pack and resends to P1 or the next candidate); P1 dies (P2 or the next candidate codes). Mode (c) ships only
  if its chaos round[^chaos-testing] passes.
- **Selection** (by the client, per upload) uses the measured uplink, RTT and loss, the node's load, and the battery and
  metered state. Proposed: a metered connection or battery uses mode (b); an uplink under about 1 Gbit/s uses mode (c);
  a fast symmetric line uses mode (a). Thresholds are set at the end; a per-account setting overrides them.

### 2.7 Reads

- The code is systematic[^systematic-code] (positions 0-3 are data), so **a read fetches the four data shards directly,
  in parallel, with no decode**.
- **Hedged read**[^hedged-read]: if a data shard is late past p95[^percentile], the client asks for a parity shard and
  decodes from the first four shards that arrive. This costs at most 25 % extra bytes, and only on slow requests.
- Shard reads are already `O_DIRECT`[^o-direct] (`store/shard/reader.rs`).

### 2.8 The optimization catalogue (each behind a switch; defaults set at the end)

**Client (AzDrive, azcloud)**:
- **SIMD (single instruction, multiple data)[^simd] Reed-Solomon[^reed-solomon] (`reed-solomon-simd`) and SIMD
  BLAKE3[^blake3]** run coding and hashing at memory speed. The `ec` layout moves into `azlin-proto`, so the client and
  the node share one implementation.
- **A pipeline of read, compress, encrypt, code and send, with pooled aligned buffers**, avoids stalls and per-chunk
  allocation.
- **Connection striping** uses 2-4 QUIC[^quic] connections per node, so that one client can use several server cores.
  Userspace QUIC is bound to one core per connection.
- **0-RTT[^0-rtt] on resumption for shard verbs** saves the handshake round trip when the client reconnects. Shard writes
  are idempotent[^idempotent] (2.5), so a repeat is harmless. It stays off until a resumed connection proves the node
  (2.3).
- **BBR[^bbr] and flow-control windows sized to the bandwidth-delay product (BDP)[^bdp]** give full rate on long, fat
  paths. This is a `noq`[^noq] option.
- **UDP generic segmentation offload (GSO)[^gso] and generic receive offload (GRO)[^gro] on Linux, and batched send on
  macOS**, mean far fewer system calls (syscalls) per gigabit. The macOS batching in `noq` (unverified) uses a private
  API, so Apple builds ship without it.
- **Multipath QUIC (`noq`)**[^multipath-quic] aggregates network interfaces and survives network switches. It is not on
  the critical path.
- **Hedged reads and the per-upload mode choice** (2.6, 2.7) improve tail latency and throughput.
- **Bufferbloat[^bufferbloat]-aware congestion control**[^congestion-control]: background sync uses a delay-based
  scavenger[^ledbat] (LEDBAT++-like) paced under the measured bottleneck, and foreground transfers use BBR. The uplink
  stays near full without wrecking the household's latency. The bufferbloat is measured in 2.9. quinn's controllers are
  pluggable; for `noq` this is unverified (check).
- **No per-file round trips**: the client packs small files, keeps many operations in flight and sends one commit for
  many files, because a round trip under load costs about 335 ms (est.) on a bufferbloated line.

**Node (the ISO)** has 14 entries, each with what it buys and a note: the XDP[^xdp] prefilter and first-packet gate on
the QUIC port; one `noq` endpoint per core, steered by an eBPF[^ebpf] reuseport program; AES-128-GCM[^aes-gcm] preferred
for QUIC; AVX-512[^avx-512] BLAKE3 and Reed-Solomon; NUMA (non-uniform memory access)[^numa] pinning; busy polling and
NAPI[^napi] knobs; `O_DIRECT`[^o-direct] aligned appends; io_uring[^io-uring] inside the disk actor (2.15), chosen only
if it measures better; `MSG_ZEROCOPY`[^msg-zerocopy]; one signature per group commit[^group-commit]; repair,
backfill[^backfill] and rebalance inside `wg0`[^wireguard]; UDP socket buffers sized for one socket per core;
AF_XDP[^af-xdp] under `noq`; and in-kernel QUIC. The last two are research, and in-kernel QUIC comes last. (full
table: tables.md, 2.8 node optimizations)

**UDP socket buffers** (the node entry above): every connection of a core shares that core's one socket, so its queue
must not overflow. Init sets `net.core.rmem_max`, `net.core.wmem_max` and `netdev_max_backlog`, and the endpoint sets
`SO_RCVBUF` and `SO_SNDBUF` on each socket. The sizes come from the lab (12); drops show as `udp_rcvbuf_drops` in
`tele` (4.3).

**AF_XDP** (the node entry above) is research, taken up only if the lab shows the kernel's UDP path as the bottleneck:
- it buys more packets per core and less CPU, but does not raise the connection count (2.5);
- with `SO_PREFER_BUSY_POLL` it comes close to DPDK (a library that drives the network card from userspace), but it
  costs a busy-polling core;
- the kernel keeps the network card, so WireGuard and nftables traffic still flows.

**io_uring settings** (the node entry above): `kernel.io_uring_disabled=1` with `io_uring_group` = s3d's group, opcodes
limited to the actor's (`IORING_REGISTER_RESTRICTIONS`), Linux 6.6+ (check on the pinned series).

**A packet's path on a node**: XDP gates only the public QUIC port. Everything else goes to nftables[^nftables], so the
node's own outbound HTTPS, DNS[^dns], NTP[^ntp], DHCP[^dhcp], ICMP[^icmp] packet-too-big and neighbour
discovery[^neighbour-discovery] replies still arrive.

```mermaid
flowchart TB
  NIC["NIC: RSS queues, ntuple drops"] --> XDP{"XDP program"}
  XDP -- "not the QUIC port" --> NFT2["nftables: WireGuard, replies to own connections, ND, ICMP policy"]
  XDP -- "Initial without a valid gate MAC" --> D2["drop, no reply"]
  XDP -- "short header with a bad CID tag" --> D3["drop"]
  XDP -- "over budget" --> D4["drop"]
  XDP -- "pass" --> NFT["nftables netdev chain, notrack"]
  NFT --> UDP["kernel UDP with GRO"]
  UDP --> RP{"reuseport eBPF: worker id from the CID"}
  RP --> W["noq workers, one per core"]
  W --> ENG["engine: BLAKE3 check, append, fdatasync, signed receipt"]
  NFT2 --> WG["kernel WireGuard: admin and cluster on wg0"]
```

### 2.9 On a real home uplink

**Measurement** with macOS `networkQuality`[^networkquality]: upload, wired, against Apple's Berlin edge.
- The upload throughput is 24.0 Mbit/s (3.0 MB/s), with 16 flows.
- The idle round trip is 10-15 ms.
- The round trip of other connections while uploading has a median of 335 ms and a maximum of 1.6 s.
- The round trip inside the loaded flows has a median of 1.4 s and a maximum of 15.8 s.
- The responsiveness under load is 11 RPM (round trips per minute): severe bufferbloat[^bufferbloat].

**Upload times** for one user on this line (goodput[^goodput] about 95 % of 24 Mbit/s, decimal GB) (est.):
- **Photos and video, mode b or c** (1.0x bytes on the uplink): 1 GB takes about 6 min, 10 GB about 58 min and 100 GB
  about 9.7 h.
- **The same, mode a** (1.5x): 1 GB takes about 9 min, 10 GB about 1.5 h and 100 GB about 14.6 h.
- **Documents and code, mode b or c** (about 3x compression, so about 0.33x bytes on the uplink): 1 GB takes about 2
  min, 10 GB about 19 min and 100 GB about 3.2 h.
- **Content already stored** (metadata only on the uplink): seconds for 1 GB, 10 GB and 100 GB.

**What follows from the numbers**:
- The uplink is the ceiling for incompressible data. The target is about 95 % of it continuously. Node work does not
  change these numbers; it is about aggregate capacity, fast clients, repair and distributed denial of service
  (DDoS)[^ddos] attacks.
- On lines like this the client decides: it picks mode (c) or (b), compresses and deduplicates[^deduplication], and uses
  a delay-based background controller[^congestion-control]. The delay-based controller should keep about 90 % of
  throughput within tens of ms of idle (est.).
- Per-file round trips under that load: 10,000 small files at one round trip each would wait about 56 min (est.).

**Against competitors**:
- Cloudwards' 2026 Filen review: a 5 GB mixed batch at a 100 Mbit/s throttle took Filen 25 min up and 7 min down; Google
  Drive and pCloud took about 7 min up, and Dropbox about 7.5 min.
- On an unthrottled gigabit line Filen still took 23 min up.
- Targets for AzDrive: about 7 min at 100 Mbit/s (the line rate); well under 2 min up and about 100 MB/s down at 1
  Gbit/s; no per-file startup delay.
- The speed advantages over Google Drive and others come from:
  - block-level delta sync[^delta-sync] (5.7);
  - small-file packing, against the "many small files" trap;
  - client-side coding with direct reads;
  - no per-user cap (fair share above 80 % link load, 4.5).

### 2.10 Placement, coding schemes and replication across zones and regions

**Placement** works like Ceph's CRUSH[^crush]: where a shard lives is computed, not looked up
(`azlin-proto/src/placement`).
1. A pack's id gives a placement group[^placement-group] (PG). There are 16,384 of them (`pg_bits` in the map).
2. The group and the signed map give a list of disks, chosen by straw2[^straw2] and weighted by disk size and age. A
   group never puts two shards on one disk.
3. The placement rule limits each level above the disk (`max_per_dc`, `max_per_server`, and whether datacenters and
   servers are used whole).
4. A "provider" level above the datacenter lets three datacenters be three providers.

**Coding schemes are configurable.** Nothing hard-codes 4+2; it is only the default.
- The map defines **storage classes**. A class has a `name`, the coding scheme[^erasure-coding] `k + m` (k data shards,
  m parity shards) and the placement rule. Example: `standard` = 4+2, `wide` = 6+3, `archive` = 10+4. For a home server
  with few disks: `single` = 1+0, `mirror` = 1+1, `small` = 2+1 (2.21).
- **Every pack records the scheme it was written with** (`meta.db`: `class`, `k`, `m`). Reads use the pack's own scheme,
  so packs of different schemes live side by side.
- **Buckets name their class.** New writes use the class's current scheme. Clients read `k` and `m` from the map for
  modes (a) and (c), and the verbs carry them. Shard positions run from 0 to `k + m - 1`.
- **The ack rule (2.6) generalizes**: a pack is "saved" at **k + 1** fsynced[^fsync] shards (5 of 6 for 4+2, 7 of 9 for
  6+3), never at k. A class without parity (`single`) has only its one shard, so it acknowledges at that shard and
  survives no disk loss; AzCtl says so wherever the class is shown.
- **Changing a scheme** (for example from 4+2 to 6+3): AzCtl signs a map epoch that changes the class. New packs use 6+3
  at once.
- **The storage nodes re-encode the old packs themselves**, with the same machinery as repair and rebalancing (2.13).
  This is storage maintenance, not an application, so it belongs on the nodes.
  - The metadata group's leader hands out batches of placement groups.
  - The node holding a pack's first shard reads k shards, computes the new `k + m` layout, writes the shards to their
    new disks, commits the pack's new scheme through the metadata group, and then deletes the old shards.
  - The job runs throttled, and repair and client traffic always come first.
- `azctl map class status` shows the progress of a scheme change. The job can pause and resume, and a pack is never
  without a complete copy in one scheme or the other.
- **Choosing a scheme against the datacenters**: with D datacenters and at most `max_per_dc` shards in each, one whole
  datacenter may fail when `k + m - max_per_dc >= k`.
  - 4+2 over 3 datacenters, 2 each: 4 remain. The data is readable.
  - 6+3 over 3 datacenters, 3 each: 6 remain. The data is readable, at 1.5x like 4+2, but with wider stripes (more disks
    per read, faster rebuilds per disk).
  - 10+4 needs at least 4 datacenters with at most 4 each.
- **AzCtl refuses a class whose rule cannot survive the failure domain[^failure-domain] it claims, and so do the
  nodes.** Every node checks every class of a new map epoch against that epoch's datacenters and servers. A node refuses
  to adopt an epoch that fails the check: it keeps the previous epoch, reports `map_rejected` in its status line and in
  the `tele` database (4.1), and pages the operator. A signature alone does not make an unsafe map acceptable.

**Stages** from one server to several datacenters, and what each survives: 2.17.

- **Erasure coding across zones, not copies**: losing a whole datacenter leaves enough shards to read everything, at
  1.5x the data.
- **Repair** (2.13): a placement group at k of `k + m` for more than an hour pages the operator. Any k shards rebuild
  the rest. Writes during a datacenter outage: 2.12.
- **The metadata group has one voter per datacenter** (three voters)[^raft], so a majority survives one datacenter. The
  voters need a small SSD.
- **The three datacenters may be in one metro region** (three buildings in Frankfurt or Amsterdam). That keeps latency
  near a millisecond, which matters because:
  - every write touches all three;
  - every read touches at least two;
  - mode (b)'s "nearest node" means the nearest datacenter.

**Replication to a second region**:
- A region is a separate cluster (`eu1`, `us1`, ...) with its own map, metadata group and nodes. A space may name
  **replica regions** (`reg_space.replicas`) if its entitlement has the `replication` feature.
- **What is copied**: ciphertext[^ciphertext] only, because the server never has anything else.
  - packs and repository objects, under the same object keys;
  - the space's head versions;
  - the account's signed team log and space chains, which are self-authenticating, so the replica verifies them itself;
  - **the account's registry segment**, continuously, in the format `account move` exports (2.4): members, devices, key
    wraps, links, requests and the entitlement. Without it nobody could decrypt or refresh after a
    promotion;
  - deletes, with retention and locks applied in both regions.
- **How**: the home region's metadata group streams every committed object to the replica region over `azlin/1`.
  - The link is region-to-region. Each region's map lists the other's anchors, signed by both operators.
  - The replica stores everything under its own storage class and rule.
  - **Asynchronous by default**[^sync-vs-async-replication]: a write is acknowledged at home (k + 1 shards). The replica
    lags by seconds; the lag is a metric with an alert.
  - **Synchronous as an option per space** (`replication = sync`): a write is acknowledged only when the replica also
    holds k + 1 shards. This is slower, and meant for customers who need no loss window.
- **Reads** may go to either region. Credentials signed by the home group's key are accepted in the replica, whose map
  lists that key.
- **One writing region at a time**: the space's head register lives at home.
- **Failover**[^failover] is a signed act, never automatic, so two regions never both accept writes.
  - An account admin or the operator signs `space_promote` for the replica.
  - Writes then continue there from the last replicated head version.
  - Commits that never reached the replica are not lost for good: devices still hold them in their local repository
    copy, and on reconnect they merge and push them again (the three-way merge[^three-way-merge] exists).
  - A test promotes a replica with the home region switched off (S43).
- **The same mechanism moves a bucket** between regions or clusters: replicate, then promote, then drop the old copy.
- **Cost**: storage in both regions (billed as such) and the bandwidth between them.

**Disaster copies outside the cluster**:
- the off-site copy of the ciphertext (stage 0; `s3d/offsite.rs`; 2.17);
- the daily encrypted export of the control databases into it;
- a small copy of the map and the metadata at a second provider;
- the cold archive (manual, one copy), which holds each archived account's registry segment with its ciphertext, so the
  export can still be decrypted.

### 2.11 The map in detail

**Contents** (`libs/cluster-map/src/map.rs`, a crate of its own, so that the apps check a map with the same code as the servers):
a tree **datacenter > server > disk**, plus:
- **the number of the form**, which stands before everything else. A program reads it before the fields and gives two different
  answers: "this map is newer than this program, update it" and "broken, or not ours". The first one it gives only after the signature
  was checked, or anybody could stop a program with a high number. The form is number 2. Once maps are in use, a field more is a new
  form; no program reads an older one, and a field that the form does not have is refused;
- `cluster` (one map per cluster, `eu1`), `epoch` (strictly increasing), `prev` (SHA-384 of the previous epoch's signed text,
  so nobody can fork the chain quietly[^hash-chain]) and `created_at`;
- `operator` (who runs the cluster, as an app shows it) and `root` (the hash of the root key, the same one that stands in an `azlin://`
  text; it never changes along the chain);
- `pg_bits` (14: 16,384 placement groups[^placement-group]), the storage classes with their rules (2.10),
  `meta_eligible` and the voter count (2.4);
- `cluster_version` (the formats nodes may write, raised only by a finalize, 2.20) and `placement_version` (which
  placement function readers and writers use; it changes only with a planned map change);
- the metadata groups' identity keys (2.4), the payments keys, and the seeds (2.3). The first identity key comes from
  the first server: AzCtl takes it only from a row with that server's own signature, shows its
  check code, and signs the next map with it;
- `key_numbers`: for each metadata group, for its identity key and for its credential key, the highest number that was given out and the
  lowest that may still sign. Every server keeps them outside the group's database, and one that joins takes them from the map.
  Without them a database that was set back to last week would make a key good again that was stolen and replaced since. There is one
  entry for each group, always one for group 0, and in the first map all numbers are 0. No later map has a lower one, and a map
  without the entry of a group is refused;
- servers: id, datacenter, signing key, the hash of its key for links and `azlin/1`, the hash of the key that secrets for it are
  sealed to (`seal`: SHA-384 over `azlin-box-id-v1`, a zero byte, the number of the suite and the key), addresses (between the
  servers, and over UDP for apps), and whether it was removed. Whoever seals a secret for a server, such as a key of a metadata group
  or the token of a database, has the whole key from the server or from a row, and uses it only when its hash is the one in the newest
  map. The three keys and the number of a server belong together for good: a machine with other keys is a new server. A removed server stays listed: it never becomes a server again, and its key joins under no
  other number;
- disks: id (never reused), server, a tag that only the node can tell the serial from, capacity, `weight_milli` (1000 = a full share
  for its capacity; lower for an old or suspect disk).

A later form brings what has no use yet: `overrides` (explicit `(pg, position) -> disk` pins) comes with the balancer, the provider as
a level above the datacenter with the first class that counts by it, and the anchors of a second region (2.10) with that region.

A disk's weight is `capacity × weight_milli / 1000` while the disk is `In`, and 0 otherwise. A server's weight is the
sum of its disks' weights, and a datacenter's weight is the sum of its servers' weights. A map of 3 datacenters × 3
servers × 12 disks is about 15 KB and always travels whole.

**Epochs and distribution**:
- The map key (suite 3: Ed25519[^ed25519] and ML-DSA-87, and both signatures must hold; in AzCtl's Keychain[^keychain]) signs the
  text of the map, byte for byte as it travels, under the domain `azlin-map-v1`[^domain-string]. The root key vouches for each map-key
  generation itself, so a stolen map key cannot name its successor. The payments key never signs maps, so a stolen payments key cannot
  add a server. When it is ended, nothing that it signed from that second on counts, and neither does the number of such a
  paper: the next good entitlement is taken whatever its number. Until it comes, an account keeps what it has.
- **Nobody signs a change that he has not read.** Before the operator signs, `azctl map plan` and the map editor of AzCtl show the same
  list with a line for each value that is another one than in the published map; of a new key it has the name, of a new server the keys
  and the addresses. Only the epoch, `prev` and the time of the map, which change every time, are left out.
- Every reader checks the signature, that the epoch is higher than the last accepted one, and that `prev` matches. A map
  that fails is ignored. An app has no chain to compare, it checks the signature and the epoch. The generation of the map key does not
  go back either: a reader that has seen a map by map key 2 takes none by map key 1, whatever its epoch and whatever the clock says.
  A node keeps the highest epoch, its hash and the numbers of the groups' keys on its own disks, not in the database that delivers the
  maps, so a database restored from an old backup brings no old map back. "The database lists no map" and "the map cannot be read" are
  two answers.
- AzCtl writes each signed epoch into the `ctl` database (4.1). Nodes read it there and cache the newest good map on
  their first data disk.
- Every request and every node-to-node message names the sender's map by its epoch and its hash (`MapMark`): the number
  alone does not say which text it means. A message with an older epoch gets `map_stale` with epoch and hash of the newer
  map; a message with a newer epoch makes the receiver fetch that map (`map_get` verb).
- Changes spread with normal traffic even while Turso[^turso] is down. AzCtl can also push a map to one node over `wg0`,
  and it spreads from there.
- AzCtl refuses to sign a placement-changing epoch while two earlier ones are still unsettled (their moves not
  finished), so old epochs never pile up. A repair epoch (one that only marks a server or datacenter out, or puts a
  replacement in a lost server's place) is exempt, so repair never waits for a rebalance.

**Placement groups** (PGs): `pg = low 14 bits of BLAKE3(stripe id)` (stripes: 2.12). 16,384 is fixed.
- Repair, rebalancing, scrub[^scrub] and progress work per PG, never per stripe: after a map change each disk evaluates
  16,384 placements and scans its index by PG ranges, instead of billions of placements.
- So many PGs give about 100 PG-shards per disk at 1,000 disks and never need a split. A PG costs only a hash bucket and
  a few counters per disk.
- The price: almost any three disks in three servers share some PG, so three overlapping failures lose a little (about
  1/16,384 per shared PG). The overlap window (2.13) matters far more than the PG count.

**The placement function**: straw2 at each level[^straw2] (weighted rendezvous hashing[^rendezvous-hashing]), **integer
math only**.
- Each candidate draws `LN_TABLE[16 uniform bits of hash(pg, position, salt, item)] / weight`; the highest draw wins. A
  change to one candidate's weight moves data only to or from that candidate.
- `place(map, pg)` returns `k + m` disks, one per position. Each position walks down from provider to datacenter to
  server to disk, on its own draws, and takes the best child that still has room under the class's rule. A dead end
  retries that position alone with a new salt, so placed positions keep their disks. A level that the rule uses whole
  ignores weights.
- **Fixed-point, not floating point**[^fixed-point], so x86_64[^cpu-architectures], aarch64 and wasm32 compute
  bit-identical placements. **Test vectors are part of the format**: a fixed map and the expected disks for a set of
  PGs, checked on all three architectures in continuous integration (CI)[^ci]. If they ever differ, readers cannot find
  data.
- **Positions are shard indexes**: position i holds shard i. Data shards (`0..k`) are read without decoding. Different
  PGs put their positions on different disks, so parity spreads over every disk.
- **Candidates for substitutes**: candidate 0 of a position is `place()`'s answer; candidate n is the answer with
  candidates `0..n-1` at weight 0. When no child has room (a whole server or datacenter out), the limits are raised by
  one, innermost level first (one more per server, then per datacenter). Writers use the first live candidate; readers
  try candidates in order, and a disk answers "not here" from its index without a seek.
- A placement costs about `(k + m) × (children per level summed)` hashes; clients cache an epoch's 16,384 placements.
- **Known imperfection**: picking several distinct children by draws gives very heavy children less than their full
  share (the multi-pick anomaly known from Ceph[^crush]). Matched hardware per level avoids it; the `overrides` balancer
  fixes it later.

**Rules for the default class (4+2)**: the maximum shards per datacenter / server / disk (`max_per`), and the levels
used whole (a level used whole ignores weights):
- **1 server**: 6 / 6 / 1; no level is used whole.
- **3 servers, 1 datacenter**: 6 / 2 / 1; servers are used whole.
- **3 datacenters × 1 server**: 2 / 2 / 1; datacenters and servers are used whole.
- **3 datacenters × 2 servers**: 2 / 1 / 1; datacenters and servers are used whole.
- **3 datacenters × 3+ servers**: 2 / 1 / 1; datacenters are used whole.
- **4+ datacenters**: 2 / 1 / 1; no level is used whole (3 of the 4 datacenters are chosen by weight).

**What moves when something joins or leaves**:
- **A disk joins server S** (the disk becomes `In`): shards move from S's other disks onto it (local copies); with 3+
  servers per datacenter they also move from S's peers. Roughly: the new disk's share of S.
- **A disk fails** (the overlay marks it out after 10 min): its shards are rebuilt on the next candidates. Roughly: all
  its shards, with k reads each.
- **A disk retires** (it becomes `Draining` with weight 0, then `Out`): its shards are copied to the next candidates
  while it still serves. Roughly: all its shards, with 1 read each.
- **A server joins a datacenter that has 2** (the level becomes "choose"): a third of the datacenter's shards move,
  inside that datacenter. Roughly: 1/3 of the datacenter.
- **A server is lost** (the overlay marks it out after 1 h; a server alone in its datacenter is marked out only as a
  datacenter, never automatically): its shards are rebuilt in its datacenter if one has room, else on the other server
  (relaxed rule). Roughly: its shards × k reads.
- **A fourth datacenter joins** (the rule becomes 3 of 4 by weight): about a quarter of all shards move. Roughly: 1/4 of
  all.
- **One server becomes three servers** (a new rule applies): 4 of each stripe's 6 shards move. Roughly: 2/3 of all.

**Datacenters grow in step**: with 2 shards per datacenter, each holds exactly a third whatever its weight, so usable
capacity is 3 × the smallest datacenter × 2/3. Adding disks to one datacenter alone adds nothing until the others
follow. The same holds for servers while a datacenter has exactly two. Buy matched hardware per level while the counts
are small.

**Liveness: up, down, out, maintenance.** Whether a disk answers now must not wait for a signature at 3 a.m.
- **The liveness overlay** lives in the metadata group (Raft-committed[^raft], so a partitioned minority cannot decide
  alone): per disk, server and datacenter, down since, out, maintenance until. It also carries disk lifecycle states of
  approved servers (2.14).
- **Down-to-out delays**, after which rebuilding starts:
  - a disk with I/O errors: at once;
  - an unreachable disk: after 10 min;
  - a server: after 1 h;
  - a datacenter: never automatically. Writes switch to substitutes after 5 min; rebuilding its data elsewhere is the
    operator's call (2.12).
  - A server that is the only one in its datacenter (stage 1') follows the datacenter rule.
- **Maintenance** (`azctl server maintenance <id> --for 30m`; a disk's compaction[^compaction] sets it for that disk):
  nothing is marked out and writes use substitutes. Rolling upgrades set it per server. The flag expires on its own.
- **Effective placement** is `place(map, with the overlay's out disks at weight 0)`. Clients never need the overlay:
  they write to the first candidate that answers and read by trying candidates.

**Balancing and full disks**:
- **Ratios**: a disk is nearfull at 85 % (reported in the daily report), backfill-full[^backfill] at 90 % (no shards
  move in) and full at 95 % (no new shards; writes use the next candidate). Capacity is ordered when the disks reach 70
  %.
- A disk that fills faster than others gets a lower `weight_milli` in the next epoch, which moves some of its PGs away.
- **Writes are never steered by free space or load**: readers would then need a lookup table for every stripe. Load may
  only choose the ingest node (mode b) and which shards to read.
- Later, an offline balancer in AzCtl will compute `overrides` (±1 PG per disk).

### 2.12 Writes and reads in the store

**Objects and stripes.** The store sees objects (packs, repository objects, drops), never files. Each object is coded in
**stripes** of up to 4 MiB[^mib]; a 4 MiB pack is one stripe. A stripe is coded `k + m`[^erasure-coding] into shards of
`stripe / k` bytes (1 MiB for 4+2).

**Upload sessions**:
- A write opens a session at the metadata group (any node takes the request and forwards it to the leader, 2.16).
  Opening the session reserves the declared size against the quota and returns a signed session token with a random
  nonce[^nonce] and a stripe limit.
- A **stripe id** is `BLAKE3-keyed(nonce, object number ‖ stripe index)`[^blake3], 128 bits. The server picks the nonce,
  so a client cannot grind ids that all land on one placement group (PG)[^placement-group] and fill its disks. A retry
  of the same stripe gets the same id. The metadata group can list every id an expired session could have used.
- A session lives 7 days. The client keeps receipts per stripe in a local journal[^journal]. After a break it resends
  only the stripes with fewer than k + 1 receipts, then commits.

**A shard write** (`shard_put`, or the ingest node's forward in mode b, 2.6) goes to the node that owns the target disk.
It carries the session token, epoch[^epoch] and hash of the map, the shard's length and BLAKE3, and the stripe's length
and BLAKE3.
- The node checks the token and checks that the disk is a valid candidate for `(pg, position)` under the newest epoch it
  knows. It appends the shard (group commit[^group-commit], 2.15) and, after `fdatasync`[^fdatasync], answers with a
  **receipt**: epoch and hash of the map, bucket[^bucket], stripe id, position, disk, length and shard BLAKE3, signed by
  the node key the map lists. The map in it is the one by which this node checked the request that it answers.
- The node can also answer `map_stale` (with the newer map's epoch and hash), not a candidate, full (the writer uses the next
  candidate) or busy (the writer retries or uses the next candidate). A repeat of a stored shard with the same hash
  returns a receipt again; a write to the same position with a different hash is refused.
- **The commit** (`pack_commit`) carries the stripe list (id, length, stripe BLAKE3) and the receipts. The metadata
  group verifies every receipt (signature, disk valid for the position in the map it holds, the acknowledgement (ack) rule),
  the quota and the compare-and-swap (CAS)[^cas] condition, then commits through Raft[^raft]. Only then does the client
  show "saved".
- The stripe's BLAKE3 sits in the object's stripe list and in every shard header, so every rebuild can check its result
  and a wrong parity shard from a buggy writer shows up instead of spreading.
- In mode (a) the client opens one connection per target node and pipelines the shards of consecutive stripes on it.
- **Default mode until the end-round measurements: (b)**; the selection rule of 2.6 replaces it once measured.

**Retries**: the writer reacts to each failure as follows.
- **A shard write times out**: the writer retries the same `(stripe, position)`; after 2 failures it uses the next
  candidate.
- **A receipt was lost**: the retry returns the same receipt.
- **The writer's map is old**: the writer fetches the new map, recomputes the candidates and resends only the positions
  whose disk changed.
- **The connection drops mid-object**: the writer resumes from the journal.
- **The commit's answer was lost**: the writer resends the commit with the same session, and the metadata group answers
  with the first result.
- **The session expires uncommitted**: the metadata group queues deletes for every stripe id it could have used (2.16).

**The ack rule in detail**:
- "Saved" means **k + 1 valid receipts per stripe**, each from a different position, on valid candidates, spread so that
  no datacenter holds more than the rule allows. With three datacenters and at most 2 shards each, 5 receipts always
  span all three. At the one-server stage it means k + 1 different disks.
- **The last shards**: the writer keeps sending the remaining shards for up to 60 s after the ack. The commit's position
  bitmap records which positions had no receipt. The metadata group queues those positions for low-priority repair (the
  stripe is at k + 1 of k + m). The repair first asks whether the late shard arrived after all.
- **A disk or server is down: substitutes.** The writer uses the next live candidate of that position, so all `k + m`
  shards are still written and the ack still needs k + 1. The limits relax from the inside out: another disk of the
  same server, then another server of the same datacenter, then another datacenter. The substitute knows it is one;
  when the home is back in, it copies the shard home and deletes its own copy.
- **A whole datacenter is down**:
  - The judgment "unreachable for 5 minutes" is made by the metadata group's voters in the remaining datacenters. They
    are a Raft majority, so a partitioned minority[^network-partition] cannot declare the others down. Before the 5
    minutes, writes wait and retry.
  - From then on, new stripes go to the remaining datacenters (3 + 3 for 4+2) and are acked at k + 1. They are recorded
    as written under the outage and pulled home when the datacenter returns.
  - Existing data then sits at k of k + m: it is readable but has no margin, and every affected PG pages the operator
    after an hour. For an outage expected to last days, the operator may rebuild that data in the remaining
    datacenters (`azctl dc out <dc>`, the relaxed rule). That moves about three quarters of the stored bytes across the
    link between them.
  - A datacenter lost for good needs a fourth to restore the 2-per-datacenter rule; until then the relaxed rule holds.
- **Never ack at k.**

**What is promised when servers fail.** Data is safe against the loss of one server as soon as its pieces are home. Data
written while a server is away is safe against the loss of another server only after the repair.
- *Home* means: all `k + m` shards lie where the placement puts them, at most 2 of 6 on one server.
- *Example.* Server 2 is away. A pack is written 3 + 3 on servers 1 and 3 and confirmed. Server 2 comes back, and a few
  seconds later server 1 fails, before the repair has brought a shard to server 2. Server 3 has 3 shards, and a read
  needs 4: this pack cannot be read until server 1 is back. When server 1 comes back with its disks, everything is
  there again. When its disks are lost for good, this pack is lost.
- Without an outage the time until all shards are home is short: the writer confirms at 5 of 6 and sends the last one for
  up to 60 s.

**One server is away: what goes on** depends on where the three servers stand.

| | All servers in one datacenter | Three datacenters with one server each |
|---|---|---|
| Reading | goes on at once | goes on at once |
| Writing | goes on at once, 3 + 3 on the two others | may wait up to 5 minutes, then goes on 3 + 3 on the two others |
| What the client hears while it waits | - | `retry_after`: wait and ask again, never "failed" |

The 5 minutes keep a short break of the line between two datacenters from doubling up everything that is written in it.

**Reads**:
- A reader prefers shards in its own datacenter. With 2 shards per datacenter, a read of 4 always crosses to another
  datacenter, which is why the three may share a metro region.
- The reader checks the stripe's BLAKE3 after every decode.
- Mode (a) clients read shards directly from the disks' nodes (`object_locate`); other clients read through any node
  (`object_get`).

### 2.13 Repair, backfill, scrub

All of it works on ciphertext[^ciphertext], by placement group (PG)[^placement-group]. No node ever needs a key.

**What each disk tracks**, per `(pg, position)`, is one of five states:
- **active**: the position is assigned to the disk and complete; the disk serves it.
- **backfilling**[^backfill]: the position is assigned, stripes are missing, and the old holder is alive; the disk
  copies the missing stripes from the old holder (1 read each).
- **recovering**: the position is assigned, stripes are missing, and no live holder exists; the disk rebuilds them from
  k other positions[^erasure-coding] (k reads each).
- **stray**: the disk holds shards it is no longer assigned; it serves reads and deletes the shards once the new holder
  reports it settled.
- **substitute**: the disk holds shards for a down home; it pushes them home when the home is back.

**How repair and backfill work**:
- **A PG's stripe list comes from its members**: every member holds one shard of each of the PG's stripes, so a new
  holder asks the old holder (or any other member) for a range scan of its index by `pg`. No metadata lookup is needed.
- Each disk reports its `(pg, position)` states to the metadata leader every minute as a compact bitmap. The leader
  derives each PG's health and settled epoch[^epoch], which AzCtl (the operator app) shows as progress.
- **Backfill after a map change**: each disk computes what it should hold and what it holds. New holders pull; old
  holders serve until the new holder is complete, then delete. An old holder refuses new shards for a moved position as
  soon as it knows the new epoch. Draining a disk is backfill (1 read per shard), never recovery (k reads).
- **Recovery**: the disk fetches k other shards (from its own datacenter first), decodes them, checks the stripe's
  BLAKE3[^blake3], re-encodes its own shard and writes it. A degraded read rebuilds only the stripe it needs and queues
  that stripe's repair.

**Priority by redundancy left.** Background work runs in this order:
1. PGs with stripes at **k of k + m** come first, at once; one that stays there for more than an hour pages the
   operator.
2. PGs that are one shard short.
3. Substitutes going home.
4. Backfill from map changes and from draining disks.
5. Balancing moves.
6. Scrub[^scrub].

Within one priority level, the PG with the most bytes at risk goes first. When a second disk fails during a rebuild,
the PGs that the two disks share jump ahead. That set is small (about 1/12 of the first disk's PG-shards with 12 disks
per server sharing the load), so the dangerous window is minutes to hours. On one server, where every PG uses 6 of the
same 12 disks, the set is 5/11 of them and the window is about 8-16 hours (est.).

**After an outage** the shards that were written 3 + 3 (2.12) lie on two servers until the repair has brought them home.
Data is safe against the loss of one server as soon as its pieces are home. Data written while a server is away is safe
against the loss of another server only after the repair. So a server that is back is not yet a reason to switch off the
next one.

**Limits, so hard disk drives (HDDs) keep serving users**:
- Each disk runs one recovery or backfill stream at a time, plus a token bucket[^token-bucket] for background I/O: up to
  50 % of the disk's time while users are active, up to 90 % when idle. The budget is in measured time (rates from the
  burn-in, 2.14), never a guessed number of input/output operations per second (IOPS).
- Background traffic takes at most 50 % of a node's network interface card (NIC)[^nic] and a configured share of each
  inter-datacenter link.
- The out delays and the maintenance flag keep reboots and upgrades from starting rebuilds.
- Shards are 1 MiB[^mib] sequential reads; background work never does small random I/O.

**Scrub** has three checks:
- **light**: the members of a PG compare a set digest of their stripe ids (a sum of `BLAKE3(id)`, kept in each disk's
  index). On a mismatch they exchange lists, and missing shards go to repair. It runs daily and costs almost nothing.
- **deep**: each disk reads every needle[^needle] and checks its BLAKE3 locally; a mismatch counts as missing. It runs
  every 4 weeks per disk at a fixed background rate. It costs ~4 days of background time per pass for a 16 TB disk at
  ~50 MB/s (est.).
- **codeword audit**[^codeword]: the audit reads all shards of a sample of stripes, decodes them and compares the result
  with the stripe's BLAKE3. It runs continuously, over ~0.1 % of stripes a week, and its cost is small.

A local check against per-shard hashes needs no comparison between replicas, so each disk scrubs on its own schedule.

**Rebuild time and durability** (4+2, 16 TB disks; background traffic at its 50 % cap of the NIC; rough, for
orientation):
- **1 Gbit/s node uplink**: refilling one 16 TB disk (64 TB read) takes ~12 days. A PG stays at k of k + m for a window
  of ~4 h. The chance per year of losing some stripes is ~8 × 10^-5 (est.).
- **10 Gbit/s node uplink**: the refill takes ~36 h, the window is ~30 min, and the chance per year is ~1 × 10^-6 (est.).
- **One server, healed locally into free space**: the refill takes 15-31 h at 75-85 % fill and the window is 8-16 h. The
  chance per year from disks is given in 2.17; the server itself dominates.
- The assumptions are 72 disks (3 datacenters × 2 servers × 12), a 3 % annual failure rate (used disks) and independent
  failures; "losing some" means three overlapping failures in three servers. The cap doubles both the refill and the
  window against full line rate, which roughly quadruples the chance.
- **Correlated failures dominate in practice** (a batch of used disks from one source, a power event, firmware). Mix
  models and batches across servers and datacenters, record batch and source in the disk ledger, and never put a whole
  batch into one level.
- Every node has 10 Gbit/s, the first node included.
- **A lost server is the bigger case.** At three servers in three datacenters, each server is a datacenter. Its loss
  leaves every PG at k until a replacement has received twice the server's data. That takes about 6 days for a
  12 × 16 TB server at 10 Gbit/s and 60 days at 1 Gbit/s, counted after the replacement's lead time (2.18).

### 2.14 Disks: the lifecycle of used disks

A disk moves through the states `New -> BurnIn (or QuickCheck) -> In -> Draining -> Out -> Retired`.
- A new **server**'s disks pass burn-in[^burn-in] before approval (2.2). A new **disk** in an approved server (a
  replacement, a filled bay) passes the same steps and goes `In` through the metadata group without a new approval,
  because its server is already trusted.
- **The disk ledger** holds two kinds of facts. The operator's facts (serial, model, firmware, capacity, source and
  batch, purchase date) are in `ops`. The node's measurements (the baseline of Self-Monitoring, Analysis and Reporting
  Technology (SMART)[^smart] values, burn-in results, state history with reasons) are in `fleet`. A disk keeps its id
  and history if it moves between servers.

**Admission** takes minutes. The disk is refused when one of these is true:
- `/sys/block/<d>/queue/zoned` is not `none` (host-managed or host-aware shingled magnetic recording, SMR[^smr]).
- The disk is rotational and ATA IDENTIFY[^ata] reports TRIM[^trim] (almost always drive-managed SMR).
- The model is on the SMR list (WD EFAX, Seagate DM00x, ...).
- SMART 5 is above a small threshold, or SMART 187, 197 or 198 is above 0.
- SMART 188 is growing, or 199 after reseating (cabling, backplane or a failing drive).
- SMART health is "failed", or a self-test failed.
- The model is not an enterprise conventional magnetic recording (CMR)[^cmr] model (an allow-list of model families).

**Admission details**:
- **Power-on hours never refuse a disk.** Age lowers `weight_milli` (for example 1000 at 0 hours to 500 at 70,000
  hours).
- `smart.rs` reads SMART over ATA pass-through[^ata-pass-through]; it needs IDENTIFY (model, serial, firmware, TRIM,
  rotation rate) and self-test control. Behind a Dell controller in PERC[^perc] "non-RAID" mode it needs the
  controller's own pass-through; in host bus adapter (HBA)[^hba] mode it works as is.
- **SAS disks** report through SCSI[^scsi]: the grown defect list (for SMART 5), the pending defects log (197), the
  error counter logs (187, 198), the non-medium error count and port log (188, 199), logical block provisioning in the
  VPD pages (the SMR hint), the informational exceptions page and SEND DIAGNOSTIC self-tests.

**Burn-in** takes 3-4 days at the lowest I/O priority. It has six steps:
1. Run a SMART short self-test.
2. Write every sector with a pattern (16-20 TB at 200-280 MB/s: about a day).
3. Read every sector back and compare (another day), timing each read: more than a handful slower than 1 s means weak
   areas.
4. Run a SMART long self-test (about a day).
5. Compare SMART before and after: any growth in 5, 187, 197 or 198 refuses the disk.
6. Measure sequential rates (outer and inner), random 1 MiB[^mib] read IOPS and `fdatasync`[^fdatasync] latency with the
   write cache on and off. These set the disk's background budget (2.13) and catch fakes.

**Skipping burn-in**: the operator may mark a disk or a whole server "skip burn-in" (a checkbox in AzCtl (the operator
app), `azctl disk burnin --skip <serial>`, `azctl server approve --skip-burnin`): new disks, a home PC, a test machine.
- The disk passes a **quick check** instead, in minutes: the admission checks above, a SMART short self-test, and a
  5-minute sample of sequential and random rates and `fdatasync` latency, which sets its background budget (2.13).
- The ledger records `burnin: skipped`, and AzCtl shows it on the disk.
- The disk's first deep scrub runs within the first week instead of on the 4-week cycle.
- On a class without parity (`single`, 2.21), AzCtl warns that an untested disk holds the only copy.

**Monitoring and automatic draining**:
- SMART snapshots are taken hourly, with a daily rollup (`disk_health` in `tele`).
- **A disk is drained automatically** (through the overlay) when SMART 5, 197 or 198 grows by more than a threshold in a
  week, read errors exceed N in a week, deep scrub finds more than M bad needles, or latency outliers persist.
- **A disk goes out at once** when writes fail, the disk vanishes or reads time out repeatedly; its shards are then
  rebuilt.
- A disk above 55 °C raises an alert.
- Every automatic action goes into the daily report; only a placement group (PG)[^placement-group] at k of k +
  m[^erasure-coding] for more than an hour pages.

**Retirement and replacement**:
- **Retire**: the disk is `Draining`; the operator waits for "drained" (`azctl disk status`); the disk goes `Out`; init
  unmounts it on request; the operator pulls it. The disk held only ciphertext[^ciphertext] under random ids; a quick
  wipe is enough for reuse.
- **Replace**: insert the new disk, run `disk rescan`, and the disk is `New`, goes through burn-in, then `In`. The dead
  disk's id is never reused.

### 2.15 On one disk: layout, needles, index, XFS

**Layout**: one XFS[^xfs] file system per disk, with append-only volume files (Haystack's design[^haystack]).

```text
/data/azlin-dataN/
  volumes/v00000001.dat    append-only, 4 GiB, preallocated with fallocate
  index.db                 the disk's shard index (SQLite); rebuilt from the needles if lost
meta/                      the metadata group's Raft log and state: on a voter's SSD
```

**Needle v2**[^needle] (`azlin-proto/src/needle.rs`): a 128-byte header, a table of block hashes, then the payload,
padded to 4 KiB[^mib]. The header holds, in this order: the magic `AZLN`, the version (2), the flags (bit 0:
tombstone[^tombstone], a delete record with no payload that carries the hash of the shard it kills; bit 1: void, found
torn[^torn-write] after a crash and marked in place), the position (which shard of the stripe), `k` and `m` (4 bits
each), the payload length, the bucket id[^bucket] (for garbage collection and quotas), the stripe id (it also picks the
placement group), the stripe length, the map epoch[^epoch] (the map epoch the shard was placed
under), the placement group (PG)[^placement-group] (the index is ordered by it), the time written (unix seconds), the
shard BLAKE3[^blake3] (of the payload), the stripe BLAKE3 (of the whole stripe) and a CRC32C[^crc32c] over bytes
0..124. (full table: tables.md, 2.15)
- **The block table** follows the header. It holds the first 4 bytes of the BLAKE3 of each 64 KiB block of the payload,
  so a read of a range checks only the blocks it covers and finds rot and torn writes. The shard's full BLAKE3 stays the
  check of whole-shard reads.
- Other flag bits are refused.

**Reads on one disk** go through a per-disk queue ordered by offset, with prefetch of the next needles.

**The per-disk index** (SQLite[^sqlite], ordered by PG so backfill and scrub scan ranges):
- The table `shards(pg, stripe, pos, bucket, volume, offset, len, epoch, written_at, dead)` has the primary key
  `(pg, stripe, pos)`.
- The other tables are `pg_digest(pg, shards, digest)`, `volumes(id, bytes, live, dead, sealed)` and
  `checkpoint(volume, offset)`.
- Moving or rebuilding a shard changes only the disks involved, never the metadata group.
- **Crash safety**: the index runs with `synchronous = off` and checkpoints every few seconds. On start the disk scans
  its volume tails after the checkpoint and re-indexes them (needle headers describe themselves). Nothing acknowledged
  is lost, because a receipt is signed only after the volume's `fdatasync`[^fdatasync].
- **Size**: about 70 bytes per shard; a 16 TB disk of 1 MiB shards holds ~16 M shards and ~1.1 GB of index. The hot
  part lives in the page cache[^page-cache]; on a node with a solid-state drive (SSD), the indexes go there.
- **Small objects**: a 10 KB object would become six shards of ~2.5 KB, each taking 4 KiB plus its header (2.4x instead
  of 1.5x). Small records go through `log_append` into the metadata group (5.13) instead.

**The write path**:
- **One writer thread per disk** collects appends for up to 5 ms or 8 MiB, writes them, calls `fdatasync` once, and then
  the node signs the batch's receipts.
- **Preallocation**: a new volume gets `fallocate`[^fallocate] for its full 4 GiB, so appends never fail for space and
  extents stay contiguous. XFS marks preallocated space "unwritten", so each batch's `fdatasync` also forces the XFS log
  once, shared by everything in the batch.
- To measure in the end round: pre-zeroing volumes during idle time; the drive's volatile write cache off; a longer
  batch window (10 ms / 16 MiB).
- **Deletes** append a tombstone needle and mark the index row dead. The shard's bytes stay in **quarantine** for about
  a week (est.) after the tombstone (2.16), so a mistaken delete is undone by clearing the tombstone.
- **Compaction**[^compaction]: a sealed volume above 30 % dead bytes is rewritten during idle time (live needles
  appended to the current volume, index rows updated, the old file deleted), throttled like repair. Needles still in
  quarantine count as live.

**XFS and the block layer**: the node uses these settings.
- **mkfs `-m crc=1,finobt=1`**: set (metadata checksums).
- **mkfs `-m reflink=0`**: set (extents are never shared).
- **mkfs `-K`**: set (no discard[^trim] pass at mkfs on conventional magnetic recording (CMR) hard disk drives).
- **mkfs agcount, log size, inode size**[^inode]: defaults (they scale with the device).
- **mount `noatime`, `logbsize=256k`**: set (no metadata writes on reads; larger log buffers for batches).
- **`allocsize`, `largeio`, `swalloc`, `discard`**: not used.
- **I/O scheduler**[^io-scheduler]: `mq-deadline` (sorts by position with bounded latency).
- **`read_ahead_kb`**[^read-ahead]: **128**.
- **`posix_fadvise(RANDOM)` on volume read handles**: set.
- **`vm.dirty_bytes` / `dirty_background_bytes`**[^dirty-pages]: 512 MiB / 64 MiB.
- **Background writers**: `sync_file_range` + periodic `fdatasync` every few MB.

**Never**:
- a large dirty pool (`vm.dirty_ratio=40`);
- more allocation groups, 2 KiB inodes or `allocsize=64m`;
- BFQ;
- a RAID[^raid] controller's write-back cache or RAID mode at all (plain host bus adapters (HBAs)[^hba] in IT mode);
- all 12 XFS logs on one shared SSD;
- Btrfs, ZFS, or one file per object.

**How the node does I/O** (1.4 rules 1, 4, 6):
- **Network**: noq[^noq] (the QUIC[^quic] library) runs on a multi-threaded tokio[^tokio] runtime, with one endpoint per
  core (2.8). It is readiness-based (epoll[^epoll]) and batches packets with generic segmentation offload (GSO)[^gso]
  and generic receive offload (GRO)[^gro].
- **Each disk is one actor**[^actor] that owns all of that disk's I/O:
  - It has one writer thread: batches of 5 ms or 8 MiB, one `fdatasync`, then signed receipts.
  - It has a fixed set of reader threads, about 16 (est.): enough requests in flight for the drive to reorder its seeks,
    with neighbouring reads merged into one.
  - **Fair between accounts**: the actor serves its queue in deficit round robin[^deficit-round-robin] over accounts,
    with repair and scrub as one more class held to their budget (2.13). One account's burst cannot hold a disk while
    others wait.
  - Its threads are created at start, and its request queues are bounded. No disk I/O goes through tokio's shared
    blocking pool, so a hung disk ties up only its own threads, and the node marks it down.
- **The disk interface** (append a batch, sync, read, with the fault layer inside it) is the simulation seam: production
  passes the real volume files, and the deterministic simulation[^deterministic-simulation] passes a simulated disk with
  the same faults.
- **Index and SQLite work** runs on its own small fixed pools, never on the network workers.
- **io_uring**[^io-uring] is not the core of the design. It is at most a backend inside the disk actor, chosen only if it
  measures better (2.8). The network stays on noq.

### 2.16 The metadata group's tables, quota, garbage, protection

**`meta.db`** (the same file also holds the registry tables of 5.3) has these tables:
- `objects` holds the space, key, version, size, times, tombstone, retention and lock state, and the stripe list
  `(stripe id, length, stripe BLAKE3, epoch hint)`[^blake3][^epoch].
- `sessions` holds the session id, space, nonce, reserved bytes, stripe limit and expiry.
- `heads` holds each space's compare-and-swap (CAS)[^cas] register and its history.
- `logs` holds the small records of the append logs[^append-log] before compaction (5.13).
- `deletes` holds rows `(pg, stripe, bucket, at)`[^bucket]: the delete queue that the members of each placement group
  (PG)[^placement-group] consume.
- `degraded` holds the stripes acknowledged (acked) with missing positions.
- `bucket_usage` holds the stored bytes and objects per bucket, plus reserved bytes.
- `liveness` holds the liveness overlay (2.11).
- `orphans` holds the sessions that ended without a commit, with nonce and stripe limit.
- The tables of the storage media (`media_stats`, `bottlenecks`, `device_leases`, `tape_cartridges`, `tape_bundles`) and
  the heat columns of `objects` are in 2.22.

**Voters keep the Raft[^raft] log and state on a solid-state drive (SSD).** A voter's disk indexes go on the same SSD
when it has room. Followers forward writes to the leader; any node takes a request for any space.

**Quota**:
- The quota counts stored bytes as received (after compression and encryption), never the raw `(k + m)/k` bytes, and
  never a size the client declares. Deleted data inside the included retention does not count; trash and versions do not
  count.
- Open sessions count their reserved bytes until commit, abort or expiry, so uncommitted shards cannot exceed the quota.

**Garbage: who decides what**, layer by layer:
- **Packs no version references**: the client's prune (5.7) decides. It sends `object_delete` after publishing the
  removal to the index, once its grace has passed; the grace is longer than any upload session.
- **Deleted objects**: retention decides. A deleted object is hidden for 72 h and restorable, and is purged after the
  retention period, on the retention tick. The grace is 72 h + the period: nothing purges early, and locks hold.
- **Stripes of purged objects**: the metadata group decides, at purge. It writes rows in `deletes` per PG.
- **Shards of deleted stripes**: the PG's members decide. They consume their `deletes` rows, append tombstones and ack;
  rows go when all members have acked. This takes minutes.
- **Shards nobody will ask for** (failed writes, expired sessions, missed deletes): the **Bloom sweep**[^bloom-filter]
  decides. Weekly, the metadata group sends each disk a Bloom filter of the live stripe ids per PG, and the disk drops
  shards not in it. The grace: only shards written more than 7 days before the filter's snapshot[^snapshot] are dropped.
- **Dead bytes in volumes**: compaction (2.15) decides, in idle time, for volumes above 30 % dead.

**Garbage collection has a ceiling.** Erasure coding does not protect against our own bug: a Bloom filter built from a
query that skipped some placement groups, or a group missing from the union during an account move, would delete live
shards everywhere. So:
- a disk refuses a Bloom filter or a delete batch that would remove more than 1 % (est.) of its live bytes. It keeps the
  shards and pages (`gc-refused`); the operator looks, then confirms or discards the batch in AzCtl (the operator app);
- every deleted shard waits in quarantine before compaction drops its bytes (2.15).

**Metadata protection**: for each store, where it lives, how damage is found and where it comes back from.
- **The Raft log**: on the SSD plus a mirror on one hard disk drive (HDD). Damage is found by a BLAKE3 per row, checked
  on every read, and by a write count per copy, compared at open. It comes back from the other copy.
- **`meta.db`**: on the SSD. Damage is found by SQLite's[^sqlite] quick check at start and hourly. It comes back from the
  newest verified snapshot plus the log replayed after it.
- **Raft snapshots**: on the SSD and its mirror (the newest two each), and off-site (see the off-site copier below).
  Damage is found by their BLAKE3. They come back from the previous snapshot, the mirror's or the off-site one.
- **Per-disk indexes**: on the SSD or the data disk. Damage is found by a quick check on open. They come back from the
  hourly copy on the data disk plus a scan of the volumes since; otherwise from the needles alone (~22 h for a full
  16 TB disk at ~200 MB/s (est.)).
- **The node's caches (control data, map)**: on the first data disk, written atomically. Damage is found by parse
  errors, and by the map's hash and signature chain[^hash-chain]. They come back from the next read of `ctl`; the map
  comes from any node.
- **The control databases**: in Turso[^turso]. Damage is found by Turso's replicas. They come back from Turso's
  point-in-time restore[^point-in-time-restore] (14 days on its Scaler plan, recommended once paying customers exist),
  plus our own daily encrypted export into the off-site copy.
- **A space's repository**: in the bucket. Damage is found by authenticated encryption and by the client. It comes back
  from its own history, retention and the client's local copy.
- **Map and release keys**: on the owner's Mac, in the Keychain[^keychain], with a biometric for every signature; never
  in continuous integration (CI) or the secrets repo. They come back from the release key's 2-of-3
  shares[^threshold-shares] (phone, a sealed file in a safe, paper); the offline next key, kept whole; and the offline
  root, which vouches for new map-key generations (2.19).
- **The payments key**: on the payments machine. It comes back from its 2-of-3 shares, kept like the release key's
  (2.4).
- **The back-office secrets and the backup's age[^age] recipients**: in the encrypted secrets repo. They come back from
  its clones and the printed age identity.

**Details of the protection**:
- **The Raft log is written synchronously to two devices.** Each append, vote, truncation and purge commits on the SSD,
  then on the mirror, before openraft[^openraft] hears that it is saved.
  - At start, the copy with the higher write count is the truth, and the other is rebuilt from it.
  - A copy whose write fails is left out until the next start, with a `meta_corrupt` event (it pages), and the log goes
    on with the other copy.
  - The mirror costs a few milliseconds per commit (measured in the end round).
- **Snapshots are verified** (quick check and BLAKE3 when made or received) and used only while their bytes still
  match. A snapshot is made every hour (and Raft makes its own every 50,000 entries).
- The off-site copier sends a full snapshot once a day and, each hour, only the database pages changed since, and keeps
  48 hours of them.
- **Recovery** uses the newest verified snapshot plus the log replayed after it (the log keeps 1,000 entries before each
  snapshot). A database that fails its check is put aside (`meta.db.broken-<time>`) and restored this way.
- **With three voters**, a damaged voter restores from its own snapshot or gets the leader's
  (InstallSnapshot[^installsnapshot]); one with both log copies lost rejoins as a learner[^learner]. One damaged voter
  never stops writes.
- **Receipted shards without a commit** are never lost track of: every write has a session. A session that ends without
  a commit becomes an `orphans` row, from which the garbage collection derives every stripe id it could have used.
- **The control-database export**: `azctl backup export --offsite` (every table, compressed, encrypted to the operator's
  age recipients) runs daily; 30 daily and 12 monthly exports are kept. `azctl backup drill` checks every table weekly
  against the digest recorded at export; quarterly, a full restore into a scratch database is done.
- **Chaos testing**[^chaos-testing] covers: SSD loss under load, flipped bytes in one log copy and in both at one row, a
  corrupted snapshot, a database that fails its check at start, and the Turso restore drill.

### 2.17 Stage 0 and the off-site copy

**Stage 0**: one server in one datacenter, shards[^erasure-coding] spread over its disks, the off-site copy, a 10 Gbit/s
link, cancelable monthly.

**The launch cluster** is stage 1' on three small rented servers in three datacenters of three providers. It has no
off-site copy of the ciphertext; it keeps the small copy of the map and the metadata at a second provider (2.10). Stage
0 stays the layout of a cluster with one server.

**The stages** (the rule is the `max_per` datacenter / server / disk limit of 2.10):
- **Stage 0**: 1 server, 12 disks, plus the off-site copy; rule 6 / 6 / 1. It survives any 2 dead disks (healed into
  free space in 5-31 h); a fire, theft or cancelled contract loses only the copy's lag. It does not survive the loss of
  the server: the cluster is offline until the server is fixed or restored (3-10 days from the copy).
- **Stage 0+**: the same with its free bays filled (17 disks); rule 6 / 6 / 1. It survives what stage 0 survives, and it
  heals a dead disk at up to 85 % fill. It does not survive what stage 0 does not survive.
- **Stage 1**: 3 servers, 1 datacenter; rule 6 / 2 / 1. It survives 2 dead disks, or 1 server. It does not survive the
  building.
- **Stage 1'**: 3 servers in 3 datacenters; rule 2 / 2 / 1. It survives 1 server or 1 datacenter, or 2 dead disks. It
  does not survive 2 servers.
- **Stage 2**: 3 datacenters × 2 servers; rule 2 / 1 / 1. It survives 1 datacenter, or any 2 servers. It does not
  survive a datacenter and one more server at once.
- **Stage 3**: 3 datacenters × 3 servers; rule 2 / 1 / 1. It survives what stage 2 survives, and a lost server rebuilds
  inside its datacenter. It does not survive what stage 2 does not survive.
- **Stage 4**: 4 datacenters; rule 2 / 1 / 1, 3 of 4. It survives a datacenter lost for good, rebuilt with full margin.

Further rules of the stages:
- Each step from one stage to the next is a signed map with a new rule. Nothing else changes (stripe size, code, needle
  format, metadata).
- **The move from stage 0 to stage 1'** moves 4 of each stripe's 6 shards, as many bytes as are stored (the times are
  in the list "over the link", below).
- **Writes during a server outage**: at stage 1 a server holds 2 shards of most placement groups
  (PGs)[^placement-group], so writes use substitutes. From stage 2 on a server holds one shard per PG and writes are
  acknowledged (ack) at 5 of 6. Rolling upgrades need no substitutes from stage 2 on and cost about a minute of downtime
  at stage 0.
- **There is no two-server stage**: with 4+2 and at most 2 shards per server, two servers hold 3 each, and losing either
  leaves 3, fewer than 4. A second server that arrives before the third may hold the off-site copy instead, if it
  stands in another building under another contract.

**Stage 0 worked out**:
- **4+2 across the 12 disks**: each PG puts its 6 shards on 6 of them, so every PG has 6 disks outside it to heal into.
  Any 2 dead disks lose nothing. A third dead disk before the first two have healed leaves the ~9 % of PGs that hold
  all three (C(9,3)/C(12,6)[^binomial-coefficient]) at 3 of 6; those stripes come back from the off-site copy.
- **The metadata group** has one voter, this server: the Raft[^raft] log on the solid-state drive (SSD) with its mirror
  on one hard disk drive (HDD). The 12 disk indexes (about 1 GB each at 85 % fill) fit on the SSD too, whose
  power-loss protection[^power-loss-protection] must be confirmed.
- **A dead disk heals into the free space of the other 11** (each lost shard goes to its position's next candidate): no
  replacement disk, no burn-in[^burn-in], no network. The provider's replacement joins later as a new disk.
- **Healing needs room**: the survivors must stay under the 90 % backfill[^backfill]-full ratio, so the fill may be at
  most `90 % × (n - d) / n` for d dead disks of n:
  - 12 disks: heals 1 dead disk at up to 82 %, and 2 at up to 75 %.
  - 17 disks (free bays filled): heals 1 dead disk at up to 85 %, and 2 at up to 79 %.
- **The fill rule**: price on 85 % (the filled box's figure); never run the 12 disks past 75 %; fill the free bays when
  the 12 reach 70 % (about 290 paying users at 30 % quota fill). If the provider cannot add disks to a running server,
  the 12 disks run to 82 %.

**Stage 0 rebuild and restore times** (est.). Disks read scattered shards at ~100 MB/s and append at ~200 MB/s;
background work gets 90 % of a disk while users are idle, 50 % while active.

**Local rebuilds, no network**: the data to rebuild, the time when users are idle and the time when users are active:
- **A dead disk at 100 users** (disks 24 % full): 3.8 TB; 5 h idle, 9 h with users active.
- **A dead disk at 75 %**: 12 TB; 15 h idle, 27 h with users active.
- **A dead disk at 85 %**: 13.6 TB; 17 h idle, 31 h with users active.
- **A second dead disk meanwhile** (the shared PGs back to 5 of 6): 5.5-6.2 TB; 8-9 h idle, 14-16 h with users active.
- **The replacement disk**, filled by backfill after burn-in: 12-13.6 TB; 17-19 h idle.

**Over the link**: the bytes involved, and the time at 1 Gbit/s and at 10 Gbit/s:
- **Uploads (mode b), all users together**: 1x in, 1.5x onto the disks. That is 125 MB/s at 1 Gbit/s and 1.25 GB/s at
  10 Gbit/s; at 10 Gbit/s the disks' ~200 MB/s appends then decide.
- **A third overlapping dead disk**, restoring the lost ~9 % of PGs from the copy: 9-10 TB; about a day at 1 Gbit/s, and
  ~2 h at 10 Gbit/s if the copy delivers.
- **The server lost**, a full restore from the copy at 100 users / 70 % / 85 %: 31 / 90 / 109 TB; 2.9 / 8.3 / 10 days at
  1 Gbit/s, and 7 h / 20 h / 1 day at 10 Gbit/s if the copy delivers.
- **The move to stage 1'** (4 of 6 shards leave), at the 50 % background cap (2.13): 31 / 90 TB; 5.8 / 16.6 days at
  1 Gbit/s, and 14 / 40 h at 10 Gbit/s.

The chance per year of losing stripes to three overlapping independent disk failures is about 3 × 10^-8 to 2 × 10^-7
(est.); the controller, backplane, power supply and building dominate, and they are what the copy is for.

**The free bays**: a T640 has 18 bays and the HDDs use 12, so 5 more (a sixth if the SSD does not take a bay; to
confirm). The new disks go `New`, then burn-in, then `In`. straw2[^straw2] moves 5/17 of all shards onto them by local
backfill (at 70 %, ~39.5 TB, 11 h idle or 22 h with users). The fill drops from 70 % to 49 %. Servers 2 and 3 follow
when the 17 disks reach 70 % (about 410 paying users at 30 % fill). Restore time argues
against growing one box further.

**The off-site copy** is kept, and more servers and colocation[^colocation] follow as soon as possible.
- **What**: every committed object as the server holds it (ciphertext[^ciphertext]), plus the metadata group's hourly
  snapshots[^snapshot] and the control databases' daily export. Nothing is decrypted or re-encrypted.
- **Where**: another provider, in another building, under another contract; **never at the server's own provider**. It
  uses Hetzner Storage Boxes[^storage-box] over WebDAV[^webdav] (`s3d/offsite.rs`).
- **How**: a copier follows the metadata group's commits in order, reads each new object through the normal read path
  and appends it to large append-only segment files (about 1 GiB[^mib] (est.)), each with an index of its objects, in
  sharded directories. Purges are copied only after the server's own retention purged them, so the copy also outlives a
  mistaken or malicious delete for the retention period.
  - A Storage Box allows at most 10 connections and shares its host's bandwidth.
  - The copy, the audit read-back (V6) and a restore use separate boxes (check the sub-account limits), and the copy is
    measured with the real file count before launch (12).
- **Not part of the ack rule**: it runs minutes behind; the daily report shows the lag, and a lag above an hour alerts.
- **Repair from the copy**: stripes the server lost beyond what parity fixes come back by ranged reads of the object
  (range support on the Storage Box to confirm), checked against the stripe's BLAKE3, re-coded and written.
- **Restore**: `azctl offsite restore` provisions a new server (or three), loads the newest snapshot and re-ingests
  the objects through the normal write path. The Storage Boxes set the pace (~1 Gbit/s per box): about 3 days at 100
  users, 10 days for a full server; several boxes in parallel may approach 10 Gbit/s (to measure).
- **What a restore re-anchors**: a restore moves back more than space heads.
  - The metadata group writes a **restore record** of the positions that survived: the last entry of the log of every
    space, team-log and space-chain positions, append-log[^append-log] sequence numbers, the event cursors' group
    epoch[^epoch] (5.13), key epochs and rekey wraps, and the entitlement[^entitlement].
  - **The operator signs it with the map key.** The group's own signature counts for nothing here (E4): whoever holds the
    servers has that key too, and could take back whatever he likes.
  - Signed are the number of the restore, whether it is about the whole storage or about one space, the time, the number
    of rows and the root of a Merkle tree[^merkle-tree] over the rows (SHA-384). A device takes no record that is about
    another space. A row is the head of a chain, or the number and the hash of the last entry of a space's log. A device
    gets the record and only the rows that it may see, each with the proof that it stands in the tree. So a guest does not
    learn which other spaces there are. A row that is missing means that this restore does not cover the chain or the
    space, and the device goes on refusing what is older than its own.
  - **Each row names the restore before it**: the number of the restore in whose history the entry of the row stands, 0
    when there is none. So a device that slept through two restores asks for exactly the records that it needs.
  - The head of a space carries the number of the newest restore that has a row for the log of this space, and 0 when
    there is none. So a space that somebody makes after the restore begins with 0. The signed head of a team log or a
    space chain carries the number of the metadata group's newest restore.
  - Devices re-anchor every one of them and send again whatever they hold beyond them (V3), so chat never reuses a
    sequence number and no fork appears.
  - The payments service submits again every entitlement it issued after the snapshot's time.
- **It comes first.** A cluster takes no account data (no uploads, no commits) until its off-site target is configured
  and has passed a check: a test object written, read back and compared. Until then uploads answer `not_ready`. Only
  the cluster's own setup is written (the map, the registry's genesis[^genesis-entry], the operator's test account).
- **If the copy stops**: a copy that has failed for 24 hours (est.) stops new uploads (`not_ready`) until it works
  again. Reads continue.
- A home cluster may switch this off (`require_offsite: false` in `node_config`, a typed confirmation in AzCtl (the
  operator app)); AzCtl then shows "no backup" on its front page.
- **It stays through stage 2 at least.** From stage 3 on, the operator decides whether it stays full or shrinks to what
  cannot be rebuilt from the shards (maps, metadata snapshots, the control databases' exports), in a small Storage Box.

### 2.18 Hardware

**Requirements for a storage server:**
- A storage server has about 12 hard disk drives (HDDs), **enterprise CMR**[^cmr] models only (conventional magnetic
  recording). A disk's age lowers its weight and never makes the system refuse the disk.
- Every server has a **10 Gbit/s** network uplink, the first server included.
- The disks are plain devices: a host bus adapter (HBA[^hba]) in IT mode makes each disk a plain `/dev/sdX`, and ATA
  pass-through[^ata-pass-through] and cache flushes reach it. RAID[^raid] is never used.
- Every metadata voter has a solid-state drive (SSD) with power-loss protection[^power-loss-protection] (the stage-0
  server is one).
- The azinit ISO[^iso-image] can be booted remotely: through iDRAC or IPMI[^ipmi] virtual media, a metadata service, or
  a rescue system.
- Servers are rented **cancelable monthly** at first; the plan is own (used) hardware in colocation[^colocation] once
  users come.

**The start** is one rented Dell T640:
- **CPU and RAM**: 2 × Xeon Silver 4108 (16 cores) and 64 GB.
- **Disks**: 12 × 16 TB SATA HDDs on "No RAID". The server has 18 bays, so 5-6 are free.
- **SSD**: a 240 GB enterprise SSD, used for boot, the Raft[^raft] log and the disk indexes.
- **Network**: 10 Gbit/s with 100 TB of traffic a month.
- **Console**: iDRAC, with remote reboot and reinstall included.
- **Terms**: cancelable monthly; delivered in 24 h.
- **Capacity**: 192 TB raw, 128 TB usable (4+2 erasure coding[^erasure-coding]), 108.8 TB sellable at 85 %.
- The 64 GB of RAM holds the hot parts of the 12 disk indexes, `meta.db`, the upload buffers and the page cache.
- TLS[^tls], BLAKE3[^blake3] and 4+2 coding at 10 Gbit/s should take a few of the 16 cores (this is measured in the end
  round).

**Prices, payments, tax and costs** (the price ladder, the cost model and break-even, price changes for existing
customers, providers, methods, VAT and the books) are in `iso/docs/PRICES.md`.

**Rebuild times by uplink.** Data is at 85 %. "Moved" is what must arrive over one server's link. Background traffic is
at its 50 % cap of the network interface card (NIC) (2.13). Each case lists the data lost, the data moved, and the
rebuild time at an uplink of 1, 2 and 10 Gbit/s:
- **stage 1': a 16 TB disk of a 12 × 16 TB server**: 13.6 TB lost, 41 TB moved; 7.6 days at 1 Gbit/s, 3.8 days at 2
  Gbit/s and 18 h at 10 Gbit/s.
- **stage 2/3: a 16 TB disk**: 13.6 TB lost, 54 TB moved; 10 days at 1 Gbit/s, 5.0 days at 2 Gbit/s and 24 h at 10
  Gbit/s.
- **stage 1': a 24 TB disk**: 20.4 TB lost, 61 TB moved; 11.3 days at 1 Gbit/s, 5.7 days at 2 Gbit/s and 27 h at 10
  Gbit/s.
- **stage 1': a lost 12 × 16 TB server (the server is its datacenter)**: 163 TB lost, 326 TB moved; 60 days at 1 Gbit/s,
  30 days at 2 Gbit/s and **6.0 days** at 10 Gbit/s.
- **stage 1': a lost 17 × 16 TB server**: 231 TB lost, 462 TB moved; 86 days at 1 Gbit/s, 43 days at 2 Gbit/s and 8.6
  days at 10 Gbit/s.
- **stage 2: a lost 12 × 16 TB server onto one replacement**: 163 TB lost, 653 TB moved; 121 days at 1 Gbit/s, 60 days
  at 2 Gbit/s and 12 days at 10 Gbit/s.
- **stage 3: a lost 12 × 24 TB server onto its 2 datacenter peers**: 245 TB lost, 490 TB per peer moved; 91 days at 1
  Gbit/s, 45 days at 2 Gbit/s and 9.1 days at 10 Gbit/s.

What these cases mean in practice:
- **A lost server's lead time comes first.** Before a byte moves, the replacement must be delivered (24 h
  for a rented server), and then either burn-in[^burn-in] (3-4 days) or the quick check (minutes, 2.14) must run. So at stage 1'
  a lost 12 × 16 TB server leaves every placement group (PG[^placement-group]) at k shards (the minimum needed to
  rebuild) for about 7 days with the quick check and 10-11 days with burn-in (est.).
- At stage 1' each server is a datacenter. Its loss leaves every PG at k until a replacement has received twice its
  data. For a rebuild of at most a week, a stage-1' server may hold about 22 TB raw at 1 Gbit/s and 220 TB at 10 Gbit/s.
- At stage 2 a lost server leaves 5 of 6 shards, so the margin survives the rebuild. From stage 3 on, a lost server's
  shards spread over its datacenter peers, and each additional server shortens the rebuild.
- Most failures need no rebuild: a rented server with a dead board or power supply is repaired with its disks kept. A
  full rebuild is for fire, flood or a lost contract.

### 2.19 Operator keys and approvals

The keys that can change the cluster belong to the owner, on the owner's Mac, and every use needs a person:
- **The release key** (Ed25519[^ed25519]) and **the map key** live in the Mac's Keychain[^keychain]. Every signature
  needs a biometric check (Touch ID, `biometryCurrentSet`); the login password alone never signs. Continuous integration
  (CI) never signs.
- **Backups**: the release key is kept as **2-of-3 shares**[^threshold-shares]: one on the paired phone, one in a
  passphrase-sealed[^sealed-object] file in a safe, and one on paper kept elsewhere. **The offline next key** stays
  whole and offline; it is what the cluster trusts after a key change.
- **The paired phone** is a second device for approvals:
  - **A release goes live only after a biometric approval on the phone.** This covers a node image, a
    Worker[^cloudflare-worker] that AzWorkspace deploys onto customers' accounts (8.3), and the browser bundle of
    `drive.azlin.io` (6.11). Nodes, AzWorkspace and the page verify a phone-signed activation statement against an
    approver list. That list changes only with two of {the release key, the offline next key, an approver device}, so a
    thief with the Mac cannot roll out a release.
  - **A release-key change** (new, import, rotation, share transfers) needs the paired phone; local Touch ID does not
    count. A time-based one-time password (TOTP[^totp]) code on the same phone is accepted as the second input.
- **Approvals travel as sealed records through the cluster**, which both the Mac and the phone reach over `azlin/1`.
  - The Mac shows "confirm with your paired phone" and appends the request, sealed to the paired phones, to an append
    log in the operator's own account (5.13).
  - The phone's app reads that log when it is opened and appends its signed approval the same way.
  - Records are checked against the paired devices' keys.
  - No iroh relay[^iroh] carries them.
  - Alert notifications (unit S28) are a separate, one-way push.
- **Pairing** is in person: the two devices exchange keys by QR code and a fingerprint check, and the device records
  form a signed key log.
- **All devices lost**: the offline recovery kit restores the operator's trust: the shares and the offline next key.
- **Every cluster gets a recovery kit.** `azctl cluster create` makes the cluster's root key, a next map key and an
  approver recovery key, and saves them as a PDF (text and QR) through the save dialog, as the paper key (7.4). AzCtl
  never uploads the PDF and keeps no copy of the root. The root is the cluster's anchor (2.3) and vouches for each
  map-key generation. So a home or company cluster whose only laptop died gets a new map key and approver from the kit,
  with no new connection strings. Azlin's own cluster uses its offline root.
- **Several clusters in one AzCtl.** Each cluster is a **project**: its own map, release and payments keys in the
  Keychain, its own databases, endpoints and connection strings, switched at the top of the sidebar (like workspaces in
  Slack). The `trial`, `live` and `dev` environments are projects of one owner.
  - Every Touch ID prompt and confirmation names the project and shows its colour, so nothing is signed for the wrong
    cluster.
  - Alerts of every project arrive in one list, each labelled with its project.
- **Assurance tiers per platform**: macOS (Secure Enclave[^secure-enclave], Touch ID) is the reference. Windows uses
  Hello[^windows-hello] (per-user scope when unpackaged). Linux signing is optional and off by default, because Linux
  cannot tell which Pluggable Authentication Modules (PAM[^pam]) module answered. No FIDO2[^fido2] or smartcard provider
  is built; it is a documented provider kind.

**Secrets on a storage node** are as few as possible, held in memory, and never lying around on disk:
- **One root**: the node seed. Every other key of the node derives from it (its node key, its WireGuard[^wireguard] key,
  the gate's keys) or is sealed to it (database tokens in the endpoints document, the credential key of a voter, the
  off-site copy's login).
- **Plaintext only in memory**: a sealed secret is opened at start, kept in locked memory (`mlock`[^mlock], no swap and
  no core dumps, which the image has none of anyway), and wiped when it is replaced. Logs, the status line, crash rings
  and `tele` never carry a secret (a test greps them).
- **On disk only sealed**: the seed itself is sealed with the server's Trusted Platform Module (TPM[^tpm]), bound to the
  signed image, where the server has one. Without a TPM it lies on the data disks, readable by whoever holds them, which
  is the provider, who can already read the memory. Everything else on disk is sealed to the seed.
- **Deleted once used**: the join code at approval; a database token at rotation; a voter's previous credential key
  at the moment the next one signs. The preshared WireGuard keys[^preshared-key] are never written at all.
- `node.json` stays where the operator put it (the kernel line[^kernel-command-line], a provider's
  user-data[^user-data]), so it carries nothing that grants anything (2.2). AzCtl reminds the operator to remove
  user-data after approval.

### 2.20 Releases and images

**One image per architecture** (`generic-x86-v1`, `generic-arm64-v80`), carrying the drivers of every checked-in
hardware profile.
- The userspace is about 69 % of the compressed image and the same for every server class; the drivers of every
  candidate server add about 1.2 MB at most to about 12 MB. So per-class images come only if the image passes 32 MiB
  compressed, or two profiles need conflicting kernel options.
- arm64 is released only once there is an ARM server. Intel microcode[^cpu-microcode] goes in for Intel servers, AMD's
  only when a profile needs it, pinned like every input.
- The image is stateless: all state lives on the data disks, in the metadata group and in the control databases.

**Hardware profiles**: a server class is captured from the real machine with `azctl server profile capture` (PCI[^pci]
devices, modaliases[^modalias], CPU, DMI[^dmi]), reviewed and merged as `iso/kernel/profiles/<slug>.toml`.
- Slugs are `<model>-<arch>[-<cpu>]-<storage>`: lower-case, at most 40 characters, never reused.
- A profile is tested before its server takes data: the configuration check keeps a server out of the map when its
  storage controllers or network interface cards (NICs) have no bound driver.

**Building and signing**:
1. Continuous integration (CI), through one manual GitHub Actions workflow, builds an **unsigned** image per tag and
   architecture: kernel, ISO[^iso-image], disk image and `manifest.json`.
2. The owner's machine downloads the image and **reproduces the same bytes** locally[^reproducible-build].
3. The owner's machine signs the manifest with the release key (2.19): Touch ID, never CI.
4. The owner's machine uploads the image into `rel` as 1 MiB `release_blobs` rows, described by an `images` row and its
   signature.
5. `azctl release verify` reads the image back like a node.

- **The manifest** (`azlin-image-v1`) names the version, architecture, CPU baseline, the security floor, the lowest
  version it may upgrade from, the built-in driver list, the covered profiles, the approvals needed, and the
  SHA-256[^sha-256] hash of every artifact and every chunk. It is byte-identical between CI and the owner's machine (it
  contains no build time).
- **Images live only in `rel`.** There is no bucket, no peer fallback and no mirror. A database outage stops upgrades
  only. An urgent fix goes to a node over the admin port on `wg0` (`azctl release push`) and is verified the same way.

**What a node checks before it runs a new image.** The storage node checks before it fetches the image. Init checks
again before `kexec_file_load`[^kexec], and decides:
1. The manifest has a release-key signature over its exact bytes, and on a release build the channel is `release`.
2. The architecture is the node's own.
3. The version is not below the running one, the floor on the boot partition, or the highest floor seen, unless a signed
   downgrade permission allows it. The running version is not below the manifest's lowest upgradable version.
4. The CPU baseline is at most the node's CPU level.
5. Every driver currently bound to a storage or network PCI function is in the manifest's driver list, so the new kernel
   can drive the disks and NICs it boots with. This is what refuses a wrong image.
6. The kernel is at most 64 MiB, and every chunk's and the whole kernel's SHA-256 match.
7. **The phone approval** (2.19): the node has an activation statement that names this manifest, signed with Face ID or
   Touch ID by an approver in the node's current approver list, and not past its expiry. The node walks the list's chain
   from the highest sequence it keeps on the boot partition. It accepts each list only with signatures from two
   different groups, so a database writer cannot hand it a shortened chain.
8. **The transparency log**[^transparency-log]: a proof that the manifest is in the log under a witnessed checkpoint
   (below).

Rollout is staged with automatic rollback. `azctl release rollout` and `release rollback` drive it, and the details of
cutting a release are in `iso/docs/RELEASES.md`.

**Mixed versions: read first, finalize, then write.** The replicated state has formats that a rollback must still read:
Raft[^raft] entry kinds, the needle format, the per-disk index and the placement function.
- A release that brings a new format first ships able to read it while still writing the old one.
- Once every node runs such a release, AzCtl raises `cluster_version` in the next map epoch ("finalize", signed). Only
  then do nodes write the new format, and only then may a voter that becomes leader commit the new entry kind.
- Automatic rollback is allowed only before finalizing; after it, fixes go forward.
- `placement_version` changes only with a planned map change (`azctl map plan`), never with a release alone.

**The transparency log**: every signed release (node images, the Workers[^cloudflare-worker] deployed onto customers'
accounts, the `drive.azlin.io` bundle, the apps) is appended to Azlin's public log, a Merkle tree[^merkle-tree] whose
checkpoints independent witnesses cosign (check: the C2SP witness protocol and who runs witnesses).
- Nodes, AzWorkspace and the apps install a release only with an inclusion proof[^inclusion-proof] under a witnessed
  checkpoint.
- So a build made for one company or one node alone would be visible to everyone, and an order to build monitoring for
  one account (3.9) could not be shipped quietly.

**If the owner or `azlin.io` is compromised**, updates must survive it. The threats are: the owner's Mac and phone
stolen or the owner coerced, a leaked release key, a compromised CI, a hijacked `azlin.io` domain or DNS[^dns], and a
taken-over Fly.io[^fly-io] or Cloudflare[^cloudflare] account. The defences work together:
1. **Keys, never domains.** Every update is checked against keys built into what is already installed, never against a
   TLS[^tls] certificate or a domain name. The apps use azul's updater (`layout/src/updater.rs`): a root key signs a
   rotatable signing-key statement with a generation number, the signing key signs a release statement (app, version,
   digest), and the updater refuses downgrades and every signing key below the highest generation it has accepted. Nodes
   check the manifest chain above. A hijacked domain can serve only files that fail these checks.
2. **The transparency log** (above): nothing installs without an inclusion proof, so even a compromised owner can only
   ship releases everyone can see.
3. **A waiting period.** Apps, nodes and Workers install a release only once it has been in the log for 72 hours (est.).
   A release marked as a security fix waits 24 hours, never less. Anyone mirroring the log can raise the alarm, and
   Azlin publishes a small monitor that anyone can run.
4. **Independent rebuilds.** Releases are reproducible. Independent rebuilders rebuild each tag and publish their signed
   hash. Apps and nodes install only after at least one independent rebuild matches, and a business policy may require
   two (check: who rebuilds; to be recruited before launch).
5. **Revocation by the offline key.** A release or signing key believed compromised is revoked by a statement signed
   with the offline next key (2.19). Apps and nodes look for revocations at every update check.
6. **Each channel** has its own checks:
   - **Desktop apps** use the updater's chain, the log proof, the waiting period and a matching rebuild.
   - **Phone apps** are signed and delivered by Apple and Google. The log records each build's hash, and the app
     compares its own hash with the log at start and says so when its hash is missing from the log.
   - **Nodes of self-hosted clusters** run an Azlin image only after that cluster's own operator approves it on their
     phone (2.19), so a compromised Azlin cannot reach them alone.
   - **The Workers on customers' accounts**: AzWorkspace deploys a release only with its log proof and after the waiting
     period, and a workspace can switch automatic updates off.
   - **`drive.azlin.io`** is the weakest channel. A service worker[^service-worker] pins the bundle's hash at the first
     visit and activates a new bundle only after checking it against the log (check: how far a malicious server can
     replace the service worker itself). An optional browser extension checks every page against the log, as WhatsApp
     Web's Code Verify does. A business may forbid browser devices, and the desktop app stays the path for high
     security.
7. **The rollout order.** A release reaches AzDrive on the desktop first, in stages (a small share of devices, then
   all). Each app reports the hash it installed and whether it runs well, as an anonymous counter per release and
   channel sent over `azlin/1` (no account, no address). The watcher compares the reported hashes with the log: a hash
   the log does not hold (a build made for some users) pages at once, and failing reports halt the rollout. The phone
   apps and the Workers follow, and the `drive.azlin.io` bundle comes last.
8. **What remains.** There is no second signer. A compromised owner can still ship one release to everyone, but only a
   public one: logged, delayed, rebuilt by others and reported by the first desktops before the other channels get it.

### 2.21 Self-hosting at home: one PC from a USB stick

The path for a person with a spare PC, and the video that shows it:
1. **AzCtl's "Add a home server" writes a USB stick**: the ISO[^iso-image] plus a small `AZLINESP` partition with this
   server's `node.json` (2.2): `"control": "node-local"`, AzCtl's admin key and a one-time join code. Boot the PC from
   it. The system runs from memory; the stick is needed only to boot.
2. **The screen lists the disks** and touches none of them:

   ```text
   azlin home node 3f9a2c1e, waiting for AzCtl | eth0 192.168.1.50 | check 4K7Q-9MZ2
   disk sda  Samsung 870 EVO 1 TB   holds: Windows (NTFS, 412 GB used)
   disk sdb  WD Red Plus 8 TB       empty
   disk sdc  WD Red Plus 8 TB       empty
   [QR code: the check code]
   ```

3. **AzCtl finds the node** on the local network and shows the same check code as the screen.
4. **AzCtl creates the cluster in one step** (Touch ID):
   - It makes the map key, and a genesis map with this server as storage and voter.
   - It sets the signup policy to `invite`.
   - It makes an approver list holding this computer's key (2.19).
   - It makes the recovery kit (root key, next map key, approver recovery key), saved as a PDF before the step completes
     (2.19).
5. **Mark the disks ready**:
   - Tick the disks to use (a disk holding data needs its name typed).
   - Choose "skip burn-in" or a full burn-in[^burn-in] (2.14); the storage class follows from the count (below).
   - AzCtl signs the map epoch, and the node formats the chosen disks and keeps its key and state on them.
6. **Connect AzDrive**: AzCtl shows an invite QR code (`azlin.io/i/...`, carrying the connection string). AzDrive on the
   laptop or phone scans it, makes the account, and starts syncing.

**What makes it work**:
- **The push design at home too**: the secret travels on the stick AzCtl wrote, so a node never waits for an unknown
  claimer.
  - The node makes its key, creates its `node-local` databases (below) and opens its admin port on `wg0` to the one
    AzCtl key in its `node.json`, and to nothing else.
  - Until it is approved, the node announces itself on the local network by mDNS[^mdns], with the hash of its join code
    so AzCtl recognizes the stick it wrote. This is the one time a node announces itself.
  - On Apple systems AzCtl browses through Bonjour[^bonjour] (`NWBrowser`), because raw mDNS on iOS needs Apple's
    multicast entitlement, requested early. The system asks the user for local-network permission, which mobile device
    management (MDM[^mdm]) cannot pre-approve on macOS; the prompt is documented for MDM admins (7.7).
  - Until disks are chosen, the key lives in memory: a reboot before step 5 starts over with a new key, and the same
    stick works again until its join code expires.
- **No disk is touched before step 5.** The console and AzCtl show what each disk holds (partitions, file systems, used
  space). A disk with data is formatted only after its name is typed.
- **Admission is relaxed for home**: non-enterprise models, solid-state drives (SSDs) and NVMe[^nvme] are accepted;
  DM-SMR[^smr] disks get a warning (slow under sustained writes) instead of a refusal; failing SMART[^smart] still
  refuses (2.14).
- **Storage classes for few disks** are picked by AzCtl from the number of disks; the failure domain is the disk (2.10):
  - **1 disk**: class `single` (1+0)[^erasure-coding]. It survives nothing: AzCtl says so and offers the off-site copy
    (2.17).
  - **2 disks**: class `mirror` (1+1). It survives one dead disk.
  - **3-5 disks**: class `small` (2+1). It survives one dead disk.
  - **6 or more disks**: class `standard` (4+2). It survives two dead disks.
  - Disks added later re-encode the data into the next class (2.10).
- **A one-machine control plane**[^control-plane]**.** A home cluster needs no Turso[^turso]:
  - The eight databases are SQLite[^sqlite] files on the node's first data disk, type `node-local` in the endpoints
    document (4.2).
  - AzCtl writes `ctl`, `rel` and `ops` through the admin port; the node writes `fleet`, `tele` and `bulk`; `accounts`
    and `biz` stay empty (no payments service, `invite`).
  - Before a second server is approved, AzCtl moves the databases to Turso or an sqld[^sqld] (`azctl db move`), because
    from then on no node may hold operator data (4.1).
- **Reaching it from outside**: at home AzDrive uses the local-network (LAN) address. Away from home it uses the public
  address that the node's port mapping[^port-mapping] reports (`port_map`, on by default for home, 2.2). The connection
  string carries both (`?lan=`).
  - On carrier-grade network address translation (NAT[^cgnat]; DS-Lite and CGNAT lines, common on German cable and
    fibre) the router can map only a carrier address. AzCtl detects it (a mapped address in 100.64.0.0/10, or one that
    differs from what the outside sees) and says so: away from home the node is then reachable only over IPv6, where the
    line has it.
- **Hardware**: the profile `home-x86` carries the drivers of common PCs: AHCI[^ahci], NVMe, the usual Intel and Realtek
  network chips, USB boot. Wired Ethernet only.
- **Updates**: AzCtl offers each signed Azlin release, and the home operator activates it with Touch ID on the computer
  (2.19, 2.20).
- **Phones** are notified through Azlin's push relay (5.13), as for every self-hosted cluster.

**The home acceptance test**: the six steps run as an end-to-end check in QEMU[^qemu], with:
- the stick AzCtl wrote (the ISO and `node.json`) attached as a USB drive;
- one disk holding a small NTFS[^ntfs] volume, which must survive untouched;
- two blank disks;
- AzCtl and AzDrive driven by their test hooks.

The video is filmed on a real PC once it passes.

### 2.22 Storage media: measured speed, tiers and tape

A cluster may mix media: solid-state drives (SSDs), hard disk drives (HDDs) and tape[^lto]. The cluster measures how
fast each device really is, records what limits each large transfer, keeps the data of one account together on a device,
and moves data between media inside a limit that the account's plan sets. Tape is planned here and tested against a
simulated drive; the first clusters hold no tape hardware.

**What is built when**:
- **With the storage layer**: the `medium` of every device in the map, the measurements, the bottleneck counters, the
  heat of objects, the bulk leases on disks, the runs per bucket on a disk, and the mover between the disk classes.
- **Planned, and tested only against the simulated drive** (below): the `archive` class on tape, the tape catalogue, the
  archive step of a plan's ladder and the `restoring` reason of `retry_after`. They arrive with a later contract
  version; nothing in the first release depends on them.

**Media and classes**:
- Every device in the map (2.11) has a `medium`: `ssd`, `hdd` or `tape`. The node reports it at admission (2.14) and the
  operator signs it with the map. The field arrives in the same map version as the other new map fields.
- A storage class (2.10) names the one medium it uses and its **first-byte promise**: `instant` (a read starts within 1
  s, est.), `minutes` (within 10 minutes, est.) or `hours`. The classes: `fast` on `ssd`; `standard` and the other disk
  classes of 2.10 on `hdd`; `archive` on `tape`.
- A class on `ssd` or `hdd` is placed as in 2.10, over the devices of its medium only.
- A class on `tape` is not placed by hash. A tape reads fast only in the order it was written, so the metadata group
  keeps a catalogue of where every bundle lies (below).
- A client learns each class's medium and promise with the map, so an app says "ready" or "archived, about 3 minutes"
  before the user asks for a file.

**Measured speed** (per device; `media_stats` in `meta.db`):
- The node times real requests. No benchmark runs after burn-in (2.14), whose result is a device's first value.
- Per device and hour the node records: the reads and the bytes read; the first-byte time (median and 99th percentile);
  the sequential read and write speed in MB/s, taken from transfers of 64 MiB or more; the time requests waited for the
  device (median and 99th percentile); the share of the hour the device was busy; the read errors.
- For a tape drive it also records the mounts, the locates (moves to a position), the back-hitches (below) and the bytes
  per mount.
- The leader keeps the hours for 30 days and daily rows for 2 years (est.). `azctl media status` shows the measured
  values of each device beside its class's promise.
- A device that misses its class's promise for a day raises the alert `media-slow`. A disk that stays below half the
  median speed of its class for 7 days (est.) is marked `slow`: reads avoid it while k other shards answer, and the
  operator may drain it (2.14).
- Placement weights stay size and age (2.10). A measured speed never moves data by itself; it feeds the read planner and
  the mover (below).

**Where the bottleneck is** (`bottlenecks` in `meta.db`):
- For every transfer of 64 MiB or more the serving node splits the elapsed time into stages: `queue` (waiting for a
  device lease or in the device's queue), `position` (a disk seek; on tape the mount and the locate), `device` (reading
  or writing the medium), `code` (erasure coding[^erasure-coding] and hashing), `link` (the node's uplink or the path
  between nodes is full) and `client` (the receiver reads slower than the node sends).
- The stage with the most time is the transfer's bottleneck. The node adds the transfer to counters per account, class,
  direction and day: the transfers, the bytes and the seconds of each stage. It stores no object key and no client
  address (5.15).
- The mover does not move an account's data to a faster class while `client` or `link` is the account's main bottleneck,
  because a faster medium would not help.
- `azctl media bottleneck` shows per class which stage limits the most bytes. `device` or `queue` asks for more or
  faster devices; `link` asks for more uplink.
- The alert `media-queue` fires when `queue` is the main bottleneck of a class for a day (est.).

**Heat** (columns of `objects`, 2.16):
- Each object row has `last_read_day` (a day number), `reads` (a counter that stops at 255), its `class` (2.10), `pin`
  (set by a client that wants the object kept ready) and, for an archived object, its `bundle`.
- A read changes the day at most once per object and day, and the leader writes these changes in batches. Heat is
  deleted with the object and is never exported.

**The ladder: how much of an account may lie in which class**:
- The entitlement (5.11) carries a ladder of at most three steps, fastest first. A step is `(class, permille)`: the
  share of the account's quota that may lie in that class. Examples: `[(standard, 1000)]`; a fast plan `[(fast, 100),
  (standard, 900)]`; a saver plan `[(standard, 200), (archive, 800)]`.
- **The ladder is a hard limit, not an average.** The mover never keeps more of an account's bytes in a step than the
  step allows, so what a full account costs is known when its price is set.
- Pinned objects count in the fastest step. A pin that does not fit is refused with `quota`, and the app shows a "kept
  ready" meter.
- A tier option `speed` (`fast`, `standard` or `saver`) in the price table picks the ladder. It is added to PRICES.md
  2.1 with the contract version that builds the ladder.

**The mover** uses the machinery of repair and of a scheme change (2.10, 2.13): the leader hands out batches; the node
that holds an object's first shard reads the object, writes it in the target class, commits the new class through the
metadata group and then deletes the old shards. An object is never without a complete copy.
- **Down**: when an account holds more bytes in a step than the step allows, its objects with the oldest `last_read_day`
  move one step down. A pinned object does not move down.
- **Up**: a read of an object in a slower class copies it into the fastest step that has room, where it stays at least 7
  days (est.). When that step is full, the account's coldest object there moves down to make room.
- An object moves at most once in 7 days (est.).
- Mover traffic runs below repair and client traffic (2.13).

**Keeping an account's data together on a device**:
- **On a disk** the unit is the bucket[^bucket]. The disk appends the needles of one upload session as one run in one
  volume (2.15) and switches to another session only at a run boundary of 64 MiB (est.). A bucket that is expected to
  fill at least one volume (4 GiB) on a disk gets volumes of its own there; the expectation is 30 % of the bucket's
  quota share on that disk. Compaction (2.15) writes live needles back grouped by bucket and in stripe order.
- **A tape cartridge can only be appended to**: a write at an earlier position destroys everything after it. So an
  account cannot have a reserved gap inside a cartridge. Instead:
  - accounts are put into **cartridge groups**. A group owns its cartridges, and no account outside the group writes
    there;
  - a group is sized from what its accounts bought: 30 % of each account's archive share, summed, fills one cartridge.
    An account whose 30 % is half a cartridge or more is a group of its own;
  - a write run sorts its batch by account, then space, then upload order, so each account's part of the run is one
    stretch;
  - a group that outgrows its cartridges gets one more; it never spills into another group's cartridges.
- A full restore of one account therefore reads a few cartridges from start to end, and two accounts in different groups
  never wait for the same cartridge.

**Bundles and the catalogue** (tape):
- The mover collects archived objects on a staging disk beside the drive and writes them as **bundles** of 1 to 4 GiB
  (est.): whole objects in order, behind a header that lists each object's bucket, key, version, length and
  BLAKE3[^blake3]. A cartridge can therefore be indexed again by reading it.
- Every bundle is written twice, to cartridges of two libraries[^tape-library] in two locations. Tape holds whole copies
  and no parity shards, so a read needs one mount. The second copy may instead be a cartridge on a shelf in another
  building (state `vaulted`); it is restored by hand.
- `tape_cartridges` holds the label, library, group, copy (0 or 1), capacity, bytes written, live bytes, state (`empty`,
  `filling`, `full`, `reclaiming`, `vaulted` or `retired`), mounts and the day of the last full read.
- `tape_bundles` holds the bundle id, cartridge, position, length, bucket and BLAKE3, one row per copy.
- **Reclamation**: a cartridge with less than 50 % live bytes (est.) is read once and its live bundles are written to a
  fresh cartridge of the same group, grouped by account. Then it is erased and used again.
- **Verification**: every cartridge is read from start to end once a year (est.) and every bundle's BLAKE3 is checked. A
  bad bundle is written again from the other copy.

**Leases: who is using a device**:
- A **bulk job** is a transfer of 1 GiB or more (est.): a large download, a restore, a mover batch or a repair. Before
  it starts, the node takes a lease per device from the leader (`device_leases`: device, job, account, kind, since,
  expires). A lease ends unless it is renewed every 30 s (est.), so a crashed job frees its devices.
- **Disks**: one bulk read lease per disk. A small read never waits for a lease; it is served between the chunks of the
  bulk job, and the fair share of 3.8 applies. A second bulk job that needs the disk reads other shards: any k of the `k
  + m` shards give the pack, so the read planner picks the k shards whose disks are free and measured fastest. The job
  waits only when fewer than k are free.
- **Tape drives**: the lease is exclusive. A request for the mounted cartridge joins the running job and is read in
  position order. A request for another cartridge takes a free drive, or the other copy's library when that one has a
  free drive; otherwise it waits.
- **What the client hears**: `retry_after` with the delay and, with the later contract version, the reason `restoring`
  with the state `queued`, `mounting` or `reading` and the place in the queue. The app shows it. The client never picks
  a device.
- **Drive time is shared**: accounts that wait for one drive take turns of at least 15 minutes (est.), and a turn ends
  only at a bundle boundary, because a change of cartridge costs minutes.
- Large reads of different accounts therefore run at the same time when they touch different devices, and queue per
  device when they do not.

**A rented tape service comes first**:
- The `archive` class has two kinds of store: a rented tape service with an S3-compatible interface, and a library of
  the operator's own (below). A service is one configured provider type with its fields, like the providers of the
  off-site copy (2.17); no provider is named in the code.
- The archive class runs on a rented service before any library is bought. The service costs more per TB than the
  operator's own disks; it is used to learn how customers restore and how long restores really take, at no capital cost.
- Everything above the store is the same: bundles, two copies, the ladder, the mover, heat, `retry_after`. For a service
  a `tape_bundles` row names the provider and the object key in place of the cartridge and the position, and a cartridge
  group is a key prefix.
- The two copies lie in two locations of the service, or one copy lies there and one at a second provider.
- The service counts as devices in `media_stats`, one per location: the first-byte time and the restore speed measured
  there size the libraries that follow.
- A service must charge nothing for retrieval and egress: restores are started by customers, and the move to the
  operator's own libraries reads every bundle once.
- That move is the mover's work: it copies bundles from the service to the libraries, commits each new place, and then
  deletes the bundle at the service.
- What a service does not teach is the hardware: drives, robots, cleaning, reclamation and shoe-shining stay behind its
  interface. The simulated drive covers their rules; a single used drive covers the practice.

**Where a library stands**:
- A library stands in a datacenter beside a storage node, never on a home line. The staging disk is in the same room.
- **The site's uplink carries all its drives at full speed.** An LTO-9 half-height drive reads 300 MB/s, which is 2.4
  Gbit/s. A site has at least 10 Gbit/s, enough for 4 such drives; a site with more drives has 25, 40 or 100 Gbit/s.
- The slowest stage of a restore is then the drive or the customer's own line, never the site. The stage `link` of the
  bottleneck counters shows when a site breaks the rule.
- A restore of 100 TB takes about 3.9 days from one drive and about 1.3 days from three drives that read three of the
  account's cartridges at once. A customer on a 1 Gbit/s line receives 100 TB in about 9.3 days at best.

**Reading and writing tape without shoe-shining[^shoe-shining]**:
- A drive never reads to the network and never writes from it. Both directions pass through the staging disk, which is
  faster than the drive.
- A write run starts when 100 GiB (est.) are staged or the oldest staged object has waited 24 h (est.). It then streams
  without a pause.
- A read job sorts what it needs on a cartridge by position and reads forward once, in whole bundles. It goes back on
  the tape only to rewind at the end.
- Requests for a cartridge are collected for 60 s (est.) before the mount, and a cartridge stays mounted for 5 minutes
  (est.) after its last request.
- `media_stats` counts per drive and cartridge the mounts, the locates, the back-hitches (the drive stopped and
  repositioned because data did not flow at its streaming speed) and the bytes per mount. The alert `tape-shoeshine`
  fires at more than 1 back-hitch per 100 GiB (est.), or at fewer than 10 GiB per mount averaged over a day (est.).

**The simulated tape drive** is the test device; no hardware is needed.
- One seam, `TapeDevice`, has two backends: the simulated drive and a real drive with a real library's robot.
- The simulated drive keeps a cartridge in a file and obeys the rules of tape. It appends only at the end of the data. A
  write at an earlier position cuts off everything after it. A locate costs time in proportion to the distance, and a
  mount, an unload and a rewind cost their times. The drive has a lowest and a highest streaming speed and counts a
  back-hitch whenever the data flow falls below the lowest. A simulated library has drives, slots and a robot with a
  move time.
- All times run on the simulation's clock, so hours of tape time pass in seconds of a test.
- **The acceptance checks** run in CI against the simulated drive:
  - `tape_roundtrip`: objects move from a disk class to the archive class (two copies) and back, byte for byte, with a
    crash injected at every step; an object is never without a complete copy.
  - `tape_no_shoeshine`: a write run of 1 TiB and a restore over a 50 MB/s link end with 0 back-hitches. The same
    restore without the staging disk shows back-hitches, which proves the counter.
  - `tape_colocation`: after 50 accounts of different quotas are archived, each account's bundles lie in its group's
    cartridges only, and a full restore of one account needs no more mounts than its cartridges plus one.
  - `tape_parallel_restores`: two accounts in different groups restore at the same time on two drives; two requests for
    one cartridge share one mount in position order; a third job hears `retry_after` with a delay that proves true.
  - `tape_lost_copy`: with one cartridge unreadable, the restore reads the other copy and the bundles are written again
    to a fresh cartridge.
  - `tape_reclaim`: after 60 % of a cartridge's bytes are deleted, the cartridge is rewritten and its live bundles stay
    grouped by account.
  - `tape_catalogue_rebuild`: the tape tables of `meta.db` are rebuilt from the bundle headers alone.
  - `media_bottleneck_names_the_stage`: a slow client, a slow link, a busy drive and a far locate are each counted under
    their own stage.
  - `ladder_is_a_hard_limit`: an account filled to its quota never holds more than a step's share in that step.
  - `bulk_reads_use_free_disks`: two bulk reads on one server run on disjoint disks when k free shards exist for each.
  - `archive_service_roundtrip`: the round trip of `tape_roundtrip` against an S3 test server that answers a read only
    after a restore delay; then the mover copies every bundle from the service to the simulated library and deletes it
    at the service.

**What the media cost**, by stage of growth: PRICES.md section 4.

---

## 3. Storage layer: network surface, DDoS floor, WireGuard, reach without UDP, fair use, reports and legal orders

### 3.1 The surface

What each machine listens on, and what it never does:
- **Storage node**: it listens on the gated QUIC[^quic] port (UDP[^udp]); on WireGuard[^wireguard] (UDP: `wg0`, and
  `wg-kx` for the key exchange only, 3.6); and on the admin and cluster ports, **on `wg0` only**. It never has any
  public TCP[^tcp] listener: no S3[^s3], no HTTPS, no TCP fallback, and no `admin_from`/`peers4` TCP fallback. If the
  overlay[^overlay-network] is down, the provider console or rescue boot is the fallback.
- **Company relay** (optional, design open, 3.7): it listens on TCP 443 inside the company. It never handles storage,
  keys, tokens or client addresses.
- **`drive.azlin.io`** (Fly.io[^fly-io], 6.11): it listens on HTTPS (the wasm[^webassembly] files and the first HTML
  page) and on the WebSocket[^websocket] bridge, whose QUIC packets go out over UDP only to nodes of signed maps. It
  never has: keys, tokens, plaintext, addresses on disk; an open proxy.
- **Payments**: it listens on HTTPS (`pay.azlin.io`): return pages, card fields and webhooks. It never handles storage.
- **`azlin.io` static page**: it listens on static HTTPS (download the app, return after paying, open links in the app
  or in `drive.azlin.io`). It never runs server logic.
- **Push relay**[^push-notification]: it listens on `azlin/1` (UDP) from nodes, and sends HTTPS out to APNs and
  FCM[^apns-fcm]. It never handles content.

**TCP on the node.** Linux cannot be built with IP but without TCP: `net/ipv4` always compiles TCP in. So the node gets
as close as the kernel allows:
- The node has no TCP listener at all, and nftables[^nftables] drops every inbound TCP packet except replies to the
  node's own connections.
- There is no TCP between nodes on any public interface: cluster, Raft[^raft], repair and backfill run inside `wg0` only
  (3.6).
- The kernel build drops these TCP-only options: kTLS[^ktls], SYN cookies[^syn-cookies] tuning, SYNPROXY[^synproxy], and
  TCP congestion modules[^tcp-congestion-control] beyond the default.
- **The one outbound TCP connection** is to the control-plane[^control-plane] databases (libsql[^libsql]/Hrana[^hrana]
  is HTTPS over TCP and Turso[^turso] offers nothing else). It is internal: nobody can connect to a node through it.
  - DNS[^dns], NTP[^ntp] with its Roughtime[^roughtime] check (2.4) and the port mapping[^port-mapping] on home routers
    (PCP, NAT-PMP; 2.2) are UDP.
  - Nodes resolve through fallback resolvers and serve a cached answer for up to 7 days when all of them fail.
  - Health is checked over `ping` (2.3), not by the node calling out.
  - The push relay is reached over `azlin/1` (5.13), not HTTPS.
- Moving the databases behind a QUIC front on the operator's side is possible later; it is a research item, not planned.

### 3.2 Goal

Provider scrubbing[^ddos-scrubbing] is **layer 0**. The software floor comes on top of it, so a storage node can face
the internet directly. The node must **look dead to a script kiddie**[^script-kiddie] and **shrug off a "normal" 1 Gbps
DDoS** (distributed denial of service)[^ddos] while legitimate traffic carries on. Out of scope: floods above the
uplink, and providers that null-route[^null-route] a target IP during large attacks (check the contract).

### 3.3 The numbers that decide it

Cloudflare's[^cloudflare] article *How to drop 10 million packets per second* (2018) measured UDP at 14 Mpps (million
packets per second) into one receive (RX) queue of a 10G network interface card (NIC), on Linux 4.14 with KPTI and
retpolines[^cpu-mitigations] on. Azlin's kernel keeps the mitigations on, so the regime matches; their hardware was
older. CPU mitigations stay on everywhere, and a guard test refuses `mitigations=off`.

How many packets per second one core or queue can drop, by where the packet dies:
- **Delivered to a userspace socket and discarded**: 175 kpps (thousand packets per second), or 333 kpps with
  conntrack[^conntrack] off.
- **BPF socket filter**[^ebpf]: 512 kpps.
- **iptables[^iptables] INPUT**: 608 kpps.
- **nftables[^nftables] ingress hook**[^netfilter-hook]: 1.53 Mpps.
- **iptables raw PREROUTING**: 1.69 Mpps.
- **tc ingress**[^tc]: 1.8 Mpps.
- **XDP[^xdp]**: **10.1 Mpps**.

1 Gbps of 64-byte frames is 1.49 Mpps. So:
1. **Today's node probably does not survive that on its iroh[^iroh] port** (est., extrapolated from the 2018 numbers):
   - The port is open to everyone.
   - Every packet is conntracked and routed before INPUT.
   - All of it ends in one userspace socket draining ~0.2-0.3 Mpps.
2. **An early drop makes it easy, and XDP matters even at 1 Gbps.** A random-source flood spreads over the receive-side
   scaling (RSS[^rss]) queues. A fixed 5-tuple[^five-tuple] flood (cheap booters[^booter]) lands on one queue: nftables
   ingress would be at ~100 % of that core, XDP at ~15 %.
3. **Conntrack before the drop is the killer**, so the public UDP port is untracked.
4. **Handshake floods are the CPU risk.** Initials[^quic-initial] are at least 1,200 bytes, so 1 Gbps is ~100k/s, and a
   full handshake costs ~100 µs (est.): ~10 of 16 cores. The gate drops them before any crypto. TLS[^tls] on TCP cannot
   be gated that way, which is why the surface is UDP only.

**Gaps in today's code**:
- `init/firewall.rs` has one `inet` table at LOCAL_IN, after routing and conntrack. It accepts ICMP[^icmp] from anyone
  and the S3[^s3] TCP and iroh UDP ports from anyone, with no limits, no `notrack`[^notrack], no meters and no
  connection caps.
- `init/mod.rs` SYSCTLS[^sysctl] has no conntrack sizing, `rp_filter`, ICMP, backlog or UDP buffer settings (2.8).
- `kernel/common.config` lacks `NF_TABLES_NETDEV`, BPF and WireGuard[^wireguard].

### 3.4 Layers

The DDoS floor has seven layers, numbered 0 to 6:
- **Layer 0** is the provider's scrubber[^ddos-scrubbing] (a selection criterion of the provider type). Default:
  recommended.
- **Layer 1** is the network card: receive-side scaling (RSS[^rss]), ring sizes, and ntuple[^ntuple] drops where
  available. Default: on.
- **Layer 2** is **XDP**[^xdp] on the QUIC[^quic] port. It does the gate, CID tags (connection ID[^connection-id] tags),
  per-source budgets for ungated packets, and counters per reason. Only PID 1[^pid-1] loads BPF[^ebpf] programs;
  unprivileged BPF stays off. Default: on.
- **Layer 3** is an nftables[^nftables] netdev chain plus raw `notrack`[^notrack] for the QUIC port. Packets are
  dropped, never rejected; there is no ICMP echo[^icmp] to strangers; IPv6 neighbour discovery (ND[^ipv6-nd]) is
  accepted from link-local addresses only. Default: on.
- **Layer 4** is QUIC itself: Retry[^quic-retry] when handshakes exceed a rate, and a handshake cap. Default: on.
- **Layer 5** is per-credential limits after authentication. Budgets for gated and relayed traffic key on the credential
  tag, never on a source IP. Default: on.
- **Layer 6** is the reaction: "under flood" mode tightens budgets and forces Retry; the watcher reports *flood, node
  fine*; AzCtl moves the seed role away from an attacked seed. Default: on.

### 3.5 The gate: WireGuard's trick on QUIC

From the WireGuard[^wireguard] paper (§5.3, 5.4.4, 5.4.7):
- `mac1` is a message authentication code (MAC[^mac]) computed with keyed-BLAKE2s[^blake2s] under `Hash("mac1----" ||
  responder public key)`. The responder always checks it and otherwise stays silent: a peer must know the responder's
  public key "in order to elicit any kind of response".
- Under load the responder also demands `mac2`, under a cookie `MAC(R, source IP || port)` where `R` changes every two
  minutes.
- The cookie reply is smaller than the message that triggered it, so it cannot amplify.

QUIC[^quic] already has the second half (Retry[^quic-retry], address validation, the 3x anti-amplification limit, RFC
9000 §8.1). The gate adds the first half:
- **Tier 1, dead to scanners.** In its first flight, the client puts `nonce || SipHash-2-4(K, nonce || DCID)`[^siphash]
  into its source connection ID (CID[^connection-id]), with `K = H("azlin-gate-v1" || node public key)`. DCID is the
  destination connection ID. The key comes from the map or the DNS TXT[^dns-txt] record. XDP[^xdp] drops every
  long-header packet[^quic-packet-headers] without a valid tag: no reply, no state, no log.
- **Server-issued CIDs** carry `worker id || random || tag` under a rotating node-secret key. XDP checks short-header
  packets statelessly, and the reuseport[^reuseport] program steers by worker id. Off-path spoofers never reach the
  connection table. Prior art: QUIC-LB, quicpipe.
- **Tier 2, accountability.** A MAC keyed by the client's credential. A node derives the secret from the key id, with no
  state. Tier 2 is **required for relayed traffic**, whose source IP is the relay's; budgets key on it.
- **Tier 3, under load.** Retry for every Initial[^quic-initial] that passed tier 1.
- **Cost in XDP.** eBPF[^ebpf] is scalar, so SipHash costs tens of ns and BLAKE2s hundreds (est.). 200 ns × 1.49 Mpps
  (million packets per second) is ~30 % of one core.
- **Needs from noq[^noq]** (unverified): a custom connection-ID generator on both sides (quinn has one), and a way to
  drop an incoming connection silently in userspace when XDP is not loaded. Otherwise Azlin carries a small patch.

Ideas that are not used, and four that are confirmed:
- **A 16-byte MAC on every packet in 2 ns** is not used as written: only the first packet carries a tag, computed with
  SipHash, which costs tens of ns.
- **The token server whitelisting client IPs in an nftables[^nftables] set** is not used: it breaks for mobile, CGNAT
  (carrier-grade NAT) and migration, and the server would store client IPs.
- **Port hopping from a cluster secret** is not used: the secret would be every client's, uploads outlive a hop window,
  and firewalls allow few ports.
- **iroh[^iroh] in the kernel (`AF_IROH`)** is not used as written. WireGuard is the realistic version, used for admin
  and node-to-node traffic. QUIC between nodes in userspace is the measured alternative (3.6, S35).
- **In-kernel QUIC at 10+ Gbit/s per core** is not supported by evidence; it is a research item.
- **A silent drop, "appears powered off"**: yes: the gate.
- **An XDP drop at line rate**: yes.
- **An unprotected node survives a normal 1 Gbps DDoS** (distributed denial of service)[^ddos]: yes, after layers 1-4.
- **The server looks dead**: yes. There is no TCP at all, and UDP is accepted only behind the gate.

**Floods as chaos faults**[^chaos-testing] (built now, run at the end):
- **Fault classes**: `flood-udp-junk` at 1.5 Mpps, `flood-udp-fixed-tuple`, `flood-initial` (100k/s without the MAC),
  `flood-initial-gated` (a paying attacker), `flood-icmp`, and `flood-relay` (against a relay).
- **Invariants**: legitimate goodput[^goodput] ≥ 90 % of baseline, p99 (99th percentile) shard commit ≤ 2x,
  conntrack[^conntrack] never full, softirq[^softirq] under a stated bound, the watcher never declares the node down,
  and `nmap -sU -sS -Pn` and `masscan`[^port-scanner] find nothing.

### 3.6 WireGuard: operator admin and node-to-node

**Nodes.**
- Nodes use kernel WireGuard[^wireguard] (`CONFIG_WIREGUARD=y`). Init configures `wg0` over generic netlink[^netlink].
- The WireGuard key derives from the node seed and is published in the map, with an overlay[^overlay-network] address
  derived from the node id (one ULA[^ula] /128 each).

**AzCtl.**
- AzCtl embeds Mullvad's **GotaTun** in-process (no root, no VPN prompt).
- GotaTun is a userspace WireGuard in Rust, a fork of BoringTun, announced 2025-12-19, on all Mullvad Android clients.
- It is licensed MPL-2.0 (allowed by `deny.toml`[^cargo-deny]), with trait abstractions for UDP sockets and in-memory
  TUN devices[^tun-device].
- An audit was announced for 2026 (unverified). Check the crates.io name: `gotatun`, not the third-party `ana-gotatun`.
  cargo-vet[^cargo-vet] applies.
- GotaTun provides the tunnel and UDP but no TCP/IP stack, so AzCtl adds a small userspace one (smoltcp[^smoltcp] or
  similar, through cargo-vet) to reach the admin port over TCP inside the tunnel.

**Operator to node.** The admin port listens on `wg0` only. Operator keys exist (`operator_keys`).

**Node to node.** Raft[^raft], cluster RPCs[^rpc], repair, backfill and rebalance run **inside `wg0` as plain framed RPC
over TCP, with no TLS[^tls] of their own**. Self-hosted nodes behind NAT (network address translation) dial out to a
public peer.
- **WireGuard is the authentication and the encryption.** A packet arriving on `wg0` from a node's overlay address can
  only come from the holder of that node's WireGuard key ("cryptokey routing"[^cryptokey-routing]), and that key is
  pinned in the signed map.
- The services bind to overlay addresses only (never `0.0.0.0`) and check every source address against the map.
- A node removed from the map is removed as a WireGuard peer at once.
- This TCP exists only on the tunnel interface: nftables[^nftables] accepts TCP only on `wg0`, and the public interface
  has no TCP at all.
- Repair reads use `sendfile`[^sendfile], so the bytes are encrypted once, in the kernel, with no userspace copy.

**Three traffic classes, never one queue:**
- **control** carries Raft (appends, votes, heartbeats[^heartbeat]), the event feed (5.13) and leases[^lease]. It uses
  its own TCP connections per peer, with `TCP_NODELAY`[^tcp-nodelay]. Priority: first.
- **rpc** carries forwards to the leader, registry reads and the other cluster RPCs. It uses its own connections.
  Priority: second.
- **bulk** carries repair, backfill, rebalance, re-encode and region streams. It uses its own connections, `sendfile`,
  BBR[^bbr], paced with `SO_MAX_PACING_RATE` to its budget (2.13). Priority: last, within its cap.

More about the traffic classes:
- **The sender enforces it.** WireGuard copies only the explicit congestion notification (ECN[^ecn]) bits of the inner
  packet to the outer one, so an inner differentiated services code point (DSCP[^dscp]) mark never reaches the network
  and routers cannot prioritize. Bulk is paced below its share of the link, so no queue builds for control packets to
  wait behind; a `prio` qdisc[^qdisc] on `wg0` sends control first when packets do wait.
- **Raft's timers fit a wide-area network (WAN)**: a heartbeat every 500 ms and an election after 3-5 s without one
  (est.), set from the measured round trip between datacenters.
- **Packet size**: `wg0`'s maximum transmission unit (MTU[^mtu]) is 1420 (1500 minus WireGuard's 80 bytes over IPv6),
  and nftables clamps TCP's maximum segment to it[^mss-clamping], so no oversized packet is silently dropped on the
  path.
- ECN is on for the inner TCP, and WireGuard carries the marks, so bulk slows down before packets drop.

**Post-quantum WireGuard.**[^post-quantum]
- **The gap.** WireGuard's handshake is classical (Curve25519[^x25519]). Someone recording node traffic today could
  decrypt it once a large quantum computer exists ("harvest now, decrypt later"[^harvest-now-decrypt-later]). The data
  encryption (ChaCha20-Poly1305[^chacha20-poly1305]) is fine; only the key exchange is at risk.
- **What WireGuard offers.** Mainline kernel WireGuard has no post-quantum handshake. It has an optional **preshared
  key** (PSK[^preshared-key]) slot, which can be filled by a post-quantum exchange that runs beside WireGuard. A PSK can
  only add security: if the post-quantum part fails, the tunnel is still as strong as plain WireGuard.
- **The design** is Mullvad's pattern, built into azinit, with the exchange on a path of its own, so it never depends on
  the key it replaces.

The exchange has four steps:
1. **A bootstrap interface, `wg-kx`**: every node also runs a second WireGuard interface on its own UDP port, with the
   same keys from the signed map and **no** preshared key. It carries only the exchange (one port, enforced by
   nftables); nothing else listens on it.
2. Over `wg-kx`, the initiator (the lower node id) generates an **ephemeral ML-KEM-1024**[^ml-kem] key pair; the
   responder encapsulates to it.
3. Both derive the 32-byte PSK with BLAKE3[^blake3] from the shared secret, both node ids and an exchange counter. The
   responder installs it on its `wg0` peer and confirms; the initiator installs it on the confirmation. A handshake
   attempted in between fails once, and WireGuard retries five seconds later.
4. They repeat every hour, whenever a peer restarts, and whenever `wg0` to a peer completes no handshake for 30 s while
   `wg-kx` still works.

Properties of the exchange:
- **No data travels without the PSK.** Services start on `wg0` toward a peer only after its PSK is installed; until then
  that peer counts as unreachable. There is no classical fallback for data.
- **A restart cannot deadlock.** A restarted node has no PSK while its peers still hold the old one, so `wg0` handshakes
  fail; `wg-kx` never uses a PSK, so the exchange runs at once and both sides install the new key.
- Recording `wg-kx` gives an attacker an ML-KEM public key and a ciphertext: useless without the ephemeral private key,
  which never leaves the initiator's memory.
- Ephemeral keys give forward secrecy[^forward-secrecy] for the post-quantum part, so no long-lived PSK exists to steal.
- There are no operator-distributed PSKs, and no Classic McEliece[^classic-mceliece].
- The attack model is a passive recorder (the real "harvest now" threat). An active attacker with a quantum computer
  during the exchange is out of scope, as it is for Mullvad.

Who uses the exchange:
- **AzCtl <-> node**: AzCtl uses Mullvad's GotaTun in-process and runs the same exchange over the node's `wg-kx`.
- The QUIC[^quic] between clients and nodes needs none of this: rustls[^rustls] prefers
  X25519MLKEM768[^hybrid-key-exchange] (5.5).
- The nodes use the kernel's WireGuard, not Mullvad's VPN.

**Never clients.** WireGuard is not used for clients: that would put per-client peer state on up to six nodes. Clients
get WireGuard's mechanism through the gate instead.

**A measured alternative: QUIC between nodes, as iroh[^iroh] does it.** WireGuard stays the design. The alternative is
measured later and adopted only if it wins on both performance and security (open question: does QUIC between nodes
replace WireGuard, which it does only if an external security review finds it no weaker and it costs at most one more
core at the bulk cap (12)?).

**What it would be:**
- Nodes talk QUIC (noq[^noq] and rustls, the stack of `azlin/1`) on a cluster UDP port that nftables opens only to the
  peer addresses in the map.
- Each side is authenticated by its key from the signed map (mutual raw-public-key TLS[^raw-public-key-tls], as iroh
  endpoints authenticate each other), with rustls's hybrid X25519MLKEM768 as the post-quantum key exchange.
- AzCtl would reach a node's admin protocol over QUIC with an operator key instead of through WireGuard.

**What it would remove:** `wg0` and `wg-kx`, Azlin's own ML-KEM preshared-key exchange, GotaTun in AzCtl, the MTU and
MSS (maximum segment size) rules, and the last TCP between nodes.

**What it would add:**
- Separate connections per traffic class, each with its own congestion controller[^congestion-controller] (a scavenger
  controller for bulk), instead of pacing and a qdisc.
- Node-to-node traffic inside the deterministic simulation[^deterministic-simulation] (1.4 rule 1), which kernel
  WireGuard and kernel TCP cannot enter.

**What S35 must answer in the lab:**
- **Performance**:
  - CPU per Gbit for bulk at the 5 Gbit/s repair cap and at full link rate, against kernel WireGuard with TCP.
  - Raft heartbeat delay while bulk fills the link, and memory per peer connection.
- **Security**:
  - The admin protocol would be reachable by anyone who passes the gate, though they would still need an operator key;
    under WireGuard it stays hidden behind a WireGuard key. Is the code that runs before authentication (noq, rustls)
    any more exposed than it already is on the client port?
  - rustls's raw-public-key client authentication, configured to accept only keys in the signed map, needs an external
    review of that configuration.
  - WireGuard's kernel code is small and widely reviewed; the alternative is userspace code that Azlin already depends
    on. Which gives a node's peers the smaller surface?
  - Post-quantum: the standard TLS hybrid against Azlin's own exchange.
- **Operation**: behaviour on restart and partition, and what the operator sees.

### 3.7 Reach without UDP: OPEN

**The problem.** Storage nodes are UDP-only[^udp]. Devices on networks that block UDP cannot reach them. Examples are
hotels and companies behind Zscaler or Palo Alto[^zscaler], which advise blocking UDP 443 so that traffic falls back to
inspectable[^tls-inspection] TCP[^tcp].

**Decided**:
- **One relay program, two uses.** The relay program forwards QUIC[^quic] packets and never terminates QUIC. Its two
  uses are:
  - **the bridge of `drive.azlin.io`**. Azlin runs it on Fly.io, for AzDrive in the browser (6.11). Browsers cannot send
    UDP, so the WebAssembly (wasm)[^webassembly] app's QUIC packets reach the bridge over a WebSocket[^websocket].
  - **the company relay**. A company runs it for its devices on networks that block UDP.

  No other relay exists.
- **Every service that writes to storage runs where UDP works.** Mail ingress runs on Wasmer WASIX[^wasix] or on a
  Fly.io machine (6.3). No Cloudflare Worker[^cloudflare-worker] talks to storage.
- **No transport inspection.** Clients keep pinning[^certificate-pinning].
- **No second protocol binding, no gateway that terminates the protocol.**
- **No TCP on storage nodes** (3.1).

**The relay** (open question: how a company deploys the relay):
- **In**: the device's QUIC packets arrive inside TLS[^tls] on TCP 443.
  - Browsers send them as WebSocket messages, one QUIC packet per message.
  - The native apps behind company proxies send them as CONNECT-UDP[^connect-udp] (RFC 9298) over HTTP/2[^http2].
  - WebTransport[^webtransport] datagrams are not used, because on many paths they are smaller than QUIC's 1,200-byte
    minimum packet (check).
- **Out**: the relay forwards the packets over UDP, only to nodes of the signed maps it serves. It holds no keys, no
  tokens and no addresses on disk (R1, 5.15).
- **At the node**: the inner Initial packet[^quic-initial] still carries the gate tag, and tier 2 of the gate (3.5) is
  required. So the node's budgets key on the credential, not on the relay's address.
  - A client without a credential yet (an anonymous link recipient) may use only `hello`, `map_get`, `price_list`,
    `link_resolve`, `link_login` and `request_upload`, under a budget per relay.
  - `link_resolve` returns a link credential for everything after (5.12).
- **Companies**: a company runs the relay with no registration at Azlin. The company may inspect the outer hop, which
  carries only sealed QUIC. The company's IT staff is told the one exemption to add: the company relay.
- **Still to verify**: which corporate proxies pass CONNECT-UDP under inspection, and QUIC-over-TCP throughput.
- **A consumer on a network that blocks UDP** (a hotel) has no path from the native apps until they leave it or use a
  VPN (open question: may the native apps fall back to the bridge of `drive.azlin.io`?).

**Provider research** (about running Rust with outbound UDP; tags: docs = verified in documentation). Outbound UDP is
available on Wasmer Edge (through WASIX; the Edge docs call TCP/UDP apps alpha / early access), Fly.io Machines, Google
Cloud Run, AWS Lambda, Railway, wasmCloud / Cosmonic (no hosted sign-up; self-host only) and a plain VM. It is not
available, or not documented, on Cloudflare Workers, Spin / Fermyon / Akamai Functions, Fastly, Deno Deploy, Vercel,
Netlify and Supabase. It is unclear, probably yes, on Cloudflare Containers. Cloudflare TURN and iroh in wasm are listed
with notes. (full table: tables.md, 3.7)

**Conclusion**: where a service needs UDP, **Wasmer Edge with WASIX** is the wasm target and **Fly.io machines** (or a
similar VM) the non-wasm one. Cloudflare Containers stays a candidate if a 5-minute test confirms outbound UDP. The
WASIX target needs quinn/noq[^noq] and rustls[^rustls] checked against Wasmer's crate forks.

### 3.8 Fair use: throttling only under congestion

The gate (3.5) stops strangers. Customers are never capped while there is room.
- **Only a congested resource throttles, and the heaviest accounts first.** Each shared resource is divided by max-min
  fairness[^max-min-fairness]: an account using less than its fair share is untouched, and the accounts above it share
  the rest. The resources are:
  - **A node's link** is congested above 80 % of the link (4.3). The node computes the fair share by
    water-filling[^water-filling] and paces only the accounts above it, through their download sending rate and their
    upload flow-control credit[^flow-control].
  - **A disk**: always fair, since any queue means contention. The disk actor runs a deficit round
    robin[^deficit-round-robin] over accounts (2.15).
  - **The metadata group's leader**[^raft] is congested when its batches are full. It fills the batches round robin over
    accounts (2.4).
  - **Handshakes** are congested above the handshake rate. The node answers with Retry[^quic-retry], then applies
    budgets per credential (3.4, layers 4-5).
- **Shares are equal by default**; a weight per plan in the price table is possible.
- **Fairness is enforced on each node**, with no cluster-wide counter, because placement spreads an account's traffic
  over every node.
- **The limits of 2.5 stay**: they protect memory (connections, streams, sessions, sizes), not throughput.
- **One budget is about cost, not congestion**: downloads beyond 3x the quota in a month (a link used as a content
  delivery network, CDN[^cdn]) are paced at a floor rate even on an idle link, because the provider bills traffic beyond
  the included volume (2.18). A public link's downloads count against its sharer's monthly budget, and each public link
  has a daily download cap set per plan (5.12).
- Illegal content and fraud are not a throughput question. They are handled through content reports, link blocks, lock
  and ban (3.9).

### 3.9 Reports, legal orders and the legal contact

Azlin does no content scanning of any kind and runs no short links. Keys stay with the people sharing; reports and
per-account switches handle abuse. The legal statements here are a careful reading, not legal advice; each (check) is
for a lawyer before launch.

**What the law and the stores ask** (check):
- **The Digital Services Act (DSA)[^dsa]**:
  - Art. 16, for every hosting provider whatever its size: an easy electronic notice mechanism; a receipt, a timely and
    careful decision, and the decision told to the notifier.
  - Art. 17: a statement of reasons to the affected user.
  - Art. 18: a suspected crime threatening life or safety goes to the authorities at once.
  - Art. 11 and 12: one point of contact for authorities and one for users.
  - Transparency reports (Art. 15) and the online-platform duties (Art. 20 onwards) do not apply to micro and small
    enterprises (Art. 15(2), Art. 19).
- **Terrorist content (Regulation 2021/784, Art. 3)**: removal within **one hour** of a removal order, with no size
  threshold. But an authority's first order to a provider comes with information on procedures **at least 12 hours
  before** it, except in emergencies.
- **e-Evidence[^e-evidence] (Regulation 2023/1543, from 18 August 2026)**: production orders within 10 days, emergencies
  within **8 hours**; preservation orders; a designated establishment that receives orders. No size threshold.
- **Apple guideline 1.2 (apps with user content)**: a way to report content with timely responses, a way to block
  abusive users, published contact information.

**Reporting**:
- **The report dialog**: in AzDrive (desktop, phone, the wasm[^webassembly] build on `drive.azlin.io`) and AzChat, the
  user opens it by right-click or long-press "Report..." on a link view, a shared file, a message or a member. The
  dialog asks for a reason from a fixed list (illegal content, child sexual abuse material (CSAM)[^csam], terrorism,
  malware, phishing, copyright, other), optional text and optional contact (never required for CSAM, Art. 16(2)). There
  is no web report form.
- **What a report carries**: the full link with its key. The reporter's app attaches it automatically, because the app
  has it. With it, Azlin can open exactly what was reported and nothing else. A report from a chat carries the reported
  records with their authors' signatures (5.13), so their sender is proven.
- **Where reports go, with no new database writer**: the app seals[^sealed-box] each report to the operator's report key
  and drops it into the operator's "reports" space through a request (AZD2, 5.12). Only AzCtl opens the reports.
  Decisions are recorded in `ops`, which AzCtl alone writes.
- **Automatic steps**: counting is per link and per account, from reports only, and no content is looked at.
  - A link reported from about three different devices (est.) pauses until decided.
  - An account whose links are reported from about five different devices (est.) within 30 days loses public (`anyone`)
    links (`links_disabled`, 5.3). Its public links pause, its owner is told why in the inbox, sharing with named people
    keeps working, and the operator can switch the links back on.
- **Deciding** (AzCtl's Reports page, `azctl account content`): the operator opens the item through the reported link
  and chooses one of: no action; block the link (`link_blocks`, every node at once); lock the account (read only); ban;
  legal hold[^legal-hold]; refer to the authorities (Art. 18; CSAM to the BKA's (Bundeskriminalamt) channel[^bka],
  check). Each decision has a reason from a fixed list plus text. Reports for CSAM, terrorism or a threat to life head
  the Reports page and the daily report. An ordinary report is decided within about 7 days (est.).
- **Telling people**: the notifier gets a receipt number at once and the decision in the app. The affected account gets
  a statement of reasons in its inbox space as a notice (7.10): what was restricted, why, on what basis, and how to
  object (a reply through the app, decided by the operator). Accounts have no email, so the inbox is the channel.
- **Blocking members** (Apple 1.2): a member blocked in AzChat or AzDrive can no longer reach the blocker: no messages,
  shares or invites. The rule is synced in the blocker's own space, and the server filters the blocker's inbox requests.
- **Self-hosted clusters**: reports go to that cluster's own operator; on a home cluster, the owner. A link on a
  customer's own domain (8.7) is the customer's to answer; Azlin can still block a link id or pause an account.

**The legal contact and orders**:
- **One address on the `azlin.io` Impressum[^impressum]** receives legal orders and emergencies; it is also the DSA
  point of contact for authorities and users. Mail to it raises an alert on the owner's phone and desktop (4.1), not
  just an unread mail. Authorities use it; users report from the apps.
- **What can be handed over**: pseudonymous account ids, sizes and coarse times, payment records from `biz` (which
  cannot be linked to an account), and ciphertext[^ciphertext]. No IP addresses (never stored, R1), no content keys and
  no file names can be handed over. The order record in `ops` lists what was handed over. For most e-Evidence orders the
  honest answer is that Azlin does not hold the data.
- **Preservation**: a legal hold on an account or space stops every purge for it until released.
- **Orders to monitor going forward**: there is no hidden switch. Logging one account's addresses would take a new
  signed release, which the transparency log[^transparency-log] shows to everyone (2.20). Such an order goes to legal
  counsel first.
- **Designated establishment** (e-Evidence): the UG (Unternehmergesellschaft)[^ug] itself (check the registration
  procedure).

---

## 4. Storage layer: control plane, databases, metrics

### 4.1 Databases: one writer each

**Rule**: every database has one writer; the three node-written ones (`fleet`, `tele` and `bulk`) have many writers,
each writing only its own signed rows. **No node ever holds a token that writes operator or payment data.** The payments
service never writes operator data.

The eight databases follow. "Node token" is the token a node holds for the database: RO (read-only), RW (read-write) or
none.
- **`ctl`** (written by AzCtl; node token RO) holds nodes, sites, buckets[^bucket], map keys and every signed map
  epoch[^epoch], `node_config` (including `desired_release`), price ladders, link blocks, takedowns, bans, legal holds
  and operator-wide revocations (each signed with the operator key), and issued join codes (token id, profile,
  datacenter, expiry, the provider's address). If it is full or lost, nodes serve from cache, where signed items never
  expire (2.4). It is backed up.
- **`rel`** (written by AzCtl; node token RO) holds `release_blobs` (1 MiB rows), `images`, `image_sigs`,
  `image_approvals`, `approver_sets` and `hw_profiles`. If it is full or lost, no update is possible and nothing else
  stops. It is rebuilt from the signed tag.
- **`ops`** (written by AzCtl; node token none) holds `rollout_log`, `operator_keys`, operator inventory (IPMI[^ipmi]
  addresses), assets, authority requests, reports and operator leases[^lease] (bucket move, rekey). It is backed up.
- **`accounts`** (written by payments, the payments service; node token none) holds the drive side: pool, claims, period
  tokens, issuer keys and archives. If it is full or lost, signups stop. It is backed up.
- **`biz`** (written by payments; node token none) holds the payer side: checkouts, refunds, provider objects, payment
  and webhook events, FX (foreign exchange), vouchers and tax. If it is full or lost: the books. It is backed up.
- **`fleet`** (written by nodes, each writing its own signed rows; node token RW for its own rows) holds join requests,
  disk states, burn-in records, node inventory, quota usage, frozen buckets and node leases. If it is full or lost,
  joins and quota freezes stall. It can be reconstructed.
- **`tele`** (written by nodes with signed rows, the watcher and the health prober; node token RW for its own rows)
  holds heartbeats[^heartbeat] (`node_status`), events, disk health, stats and rollups, `node_stats`, service status,
  canary runs[^canary-account], flood counters, pages, alerts, capacity forecasts (4.3) and CT state. It is droppable;
  the watcher pages on missing heartbeats.
- **`bulk`** (written by nodes; node token RW for its own rows) holds logs, boot records, crash rings, event archives
  and cold bundle bodies. It is droppable; nodes keep a ring.

Further rules:
- **Payer and drive stay in separate databases** (`biz` and `accounts`), so one leak does not link them.
- **The business database has fields for every legal process** (content reports, authority requests, chargebacks, returns),
  none linking payers to accounts.
- **Node-written rows are signed by the node**, because an unsigned `node_status` could hide lost redundancy from the
  watcher, and lost redundancy pages.
- **Operator rows that take access away are signed too.** Link blocks, takedowns, bans, legal holds and operator-wide
  revocations in `ctl` carry the signature of a map key that may sign `orders`. Nodes ignore unsigned ones, and the
  metadata group checks each one again with the map keys that it keeps itself. So a Turso[^turso] insider or
  a leaked AzCtl token can neither block a link nor revoke a device nor hold a space (a hold would also block erasure,
  5.17). More than about 20 (est.) such rows in an hour raise an alert in AzCtl.
- **What the operator signed also reaches a server without a database.** AzCtl gives the map and the endpoints documents
  (below) to every server that it reaches, and the servers pass them on: in the answer to a ping each says by one hash
  which ones it has, and whoever has others asks for the newer ones. The signature and the number decide, never the way.
  A new server gets its first endpoints document in the answer to its join request in `fleet`.
- **Evidence of a crash**: each node keeps a crash and log ring[^ring-buffer] on its first data disk, and the kernel
  keeps its panic output in reserved memory (pstore[^pstore]). Both go to `bulk` after the next good boot. A "diagnose"
  entry in the signed ISO's[^iso-image] boot menu writes the ring to the `AZLINESP` volume, for a node that no longer
  boots far enough to send it.
- **The registry** (in `meta.db`) holds these items, not a database: drive members, device keys, recovery keys, share
  grants, public links, drive revocations, the lockdown log, entitlement[^entitlement] snapshots.
- **Rate limits** live in RAM (R1), never in a database.
- **Not in the storage layer**: identity (the identity service's own database, 7.3) and any people directory. A people
  directory, if ever built, is a separate service with VRF-blinded[^vrf] labels like Meta's `akd`, never answered by
  storage nodes.
- **Alerts: detected inside, delivered from outside.** No storage node makes an outgoing call to deliver an alert.
  - **The watcher** runs on the metadata group's leader[^raft] and reads what it watches. It writes pages and alerts to
    `tele`. The leader also writes the capacity status (`tele`) and quota usage (`fleet`), as signed rows of its node. A
    page it cannot write to `tele` (Turso down) waits, until the write succeeds, in a small replicated outbox in the
    metadata group of about 100 pages (est.). Pages are never dropped.
  - **What pages**: a placement group (PG)[^placement-group] at k of `k + m`[^erasure-coding] for more than an hour
    (lost redundancy), and **`service-lost`**, for a cluster that stops serving while it loses no redundancy. The
    watcher cannot judge `service-lost` alone, because it runs on the leader that may be the problem, so the prober
    judges it from outside, by these signs:
    - no metadata entry committed for about 5 minutes (est.) (the leader commits a tick entry every minute even when
      idle; the prober reads each node's last commit index and time through `ping`, 2.3, with an operator credential
      that allows `ping` only);
    - refreshes failing for the canary account;
    - `ctl` unreachable from the nodes for about 6 hours (est.);
    - a voter stopped on the same entry three times (2.4).
  - **The legal address** (3.9) is the one other alert that reaches the owner at once. Mail to it is delivered into a
    mailbox of Azlin's own workspace (8.6). AzCtl on the desktop and on the phone watch that mail space, so every
    arrival raises an alert through the path below.
  - **The health prober** (`azctl watch`) is a small native program on a machine outside the cluster. The advice is two
    probers, at two providers. Every minute it pings every server over `azlin/1`, reads the new pages from `tele` and
    delivers them. Turso sits outside the cluster, so pages and results survive a full outage. It uses no third-party
    service and needs no signup.
  - **AzCtl on the desktop**, while it is open, does the same every minute: it reads `tele`, runs `azctl ping`, and
    shows a system notification for every new page, with a badge counting open ones.
  - **AzCtl on the phone** cannot poll in the background, so it gets a push notification[^push-notification]:
    1. It registers its push token[^push-token], sealed[^sealed-box] to the push relay's key, in `ctl`.
    2. The prober sends that token and the alert, encrypted to the operator's key, to the push relay (5.13).
    3. Apple or Google carry only ciphertext[^ciphertext], and an extension in the app decrypts and shows the alert.
    4. Tapping the alert opens AzCtl on the alert.
  - **Silence is an alert too**: the two probers watch each other's heartbeats in `tele`. When one has written none for
    15 minutes, the other pushes "the prober at \<provider> is down" to the phones.
  - Other channels (a chat webhook[^webhook], mail) are optional extra deliveries from the prober.
- **Three environments** (`trial`, `live`, local `dev`) mean eight databases each. Each environment has its own databases
  and keys, and `azctl --env` chooses the environment.

**Tokens**. RO means read-only, RW means read-write, and RW own means read-write for the party's own rows. Each party
holds these tokens:
- **A node**: `ctl` RO, `rel` RO, `fleet` RW own, `tele` RW own and `bulk` RW own; none for `ops`, `accounts` and `biz`.
- **The watcher (on the leader)**: `ctl` RO; `fleet` RW own (quota usage); `tele` RW own (pages, capacity); none for
  `rel`, `ops`, `accounts`, `biz` and `bulk`.
- **The health prober**: `ctl` RO (the map, push registrations); `tele` RO for pages and RW for its own rows; none for
  `rel`, `ops`, `accounts`, `biz`, `fleet` and `bulk`.
- **Payments**: `accounts` RW and `biz` RW; none for `ctl`, `rel`, `ops`, `fleet`, `tele` and `bulk`.
- **AzCtl**: `ctl` RW, `rel` RW and `ops` RW; `accounts` RO, `biz` RO, `fleet` RO, `tele` RO and `bulk` RO.
- **A new server, before approval**: `fleet` RW, through the `fleet` token in its `node.json`: it adds its join request
  and reads its answer; none for the other databases.

Rules for tokens:
- **Tokens are scoped to one database.** Production is Turso Cloud, and the owner creates the tokens in its web UI.
  Turso's published API offers no per-table permissions, so a token is read-only or read-write for one whole database; a
  test on a throw-away database confirms what each option does (C04). A group token, which
  reaches several databases, is never used.
  - AzCtl seals each token to each node in the endpoints document after approval. Nodes share a database's token; what
    separates them is the signature on every row they write.
  - The one token a server holds before approval is the `fleet` token in its `node.json` (2.2), because `fleet` grants
    nothing (signed rows, reconstructible).
  - Turso invalidates all tokens of a database at once (one click in its web UI), also new ones. So a planned rotation
    makes new tokens and lets the old ones run out by their date. Removing one node, or a `node.json`
    that may have leaked, therefore means new tokens for that database for every other node, through the next endpoints
    document (`azctl db rotate`, below).
- **Rotating tokens and moving databases** (`azctl db rotate <db>`, `azctl db move <db> --to <url>`):
  1. For a move, AzCtl creates the new database and copies the data (an export and import, or the provider's branch or
     copy feature). For a rotation, it mints new tokens.
  2. AzCtl signs a new **endpoints document** (the next epoch). Per database it lists the new URL as primary and the old
     one as a read-only fallback for a grace period, and the new tokens sealed to each node's key.
  3. AzCtl pushes the document over the admin port on `wg0`[^wireguard] to every node it reaches, and also writes it
     into the old `ctl`. Nodes pass it on to their peers; the higher epoch wins and the signature is checked.
  4. Each node tests the new tokens before it switches (1.4 rule 9): a read on every new URL, plus a write of its own
     heartbeat row for `fleet`, `tele` and `bulk`. It switches when the test passes. Otherwise it keeps the old tokens,
     shows `db <name>: new token refused` in its status line, and reports the failure to `tele` over the old connection.
  5. AzCtl shows which nodes have switched. After the grace period, once every node has switched, it deletes the old
     database. After a rotation the old tokens run out by their date.
  6. When a token was stolen (`azctl db rotate <db> --stolen`), all tokens of the database end first. The nodes work
     with their copies until the new document reaches them.
  - The endpoints document never travels only through the database being changed, because a node locked out of it could
    not read it.
- **Writers enforce their own caps** (ring sizes, time-to-live values (TTLs)[^ttl], rows per node). A failed write to
  `fleet`, `tele` or `bulk` is dropped and counted, never fatal.
- **The update path needs only `rel` and `ctl`, read-only**, so a log flood can never block an update.

**Flows across databases**. No transaction ever spans two databases, and none is needed:
- each flow moves one way, from one source of truth, in steps that are harmless to repeat;
- a flow that stops halfway resumes from its source, and nothing is rolled back;
- the split itself is for privacy (payer and drive kept apart) and to limit what one leaked token can reach.

Each flow below has a source of truth, steps, something that makes a repeat harmless, and someone who resumes it:
- **A payment: signup, upgrade, renewal.** The source of truth is the provider's event. The steps, in order: `biz` (the
  payment), then `accounts` (claim, period), then an entitlement signed with the payments key, then the account's
  metadata group. A repeat is harmless because of the provider's event id and the entitlement's version (the higher
  wins). The payments service resumes it, on the next webhook or its poll of the provider.
- **A refund or chargeback.** The source of truth is the provider's event. The steps, in order: `biz`, then `accounts`
  (the period shortened), then a new entitlement. A repeat is harmless because of the provider's event id and the
  entitlement's version. It is resumed as a payment is.
- **A period ends unpaid, a downgrade.** The source of truth is the period in `accounts`. The steps, in order: an
  entitlement for the lower plan, then the metadata group sets read-only (6.10 V7). A repeat is harmless because of the
  entitlement's version. The payments service's daily pass resumes it.
- **A node joins.** The source of truth is the join request in `fleet`. The steps, in order: approval signed in AzCtl,
  then `ctl` (node row, new map epoch), then tokens sealed to the node in the endpoints document, then the node adopts
  them. A repeat is harmless because of the join-code hash and the map epoch. AzCtl resumes it at the next approve; the
  node keeps polling.
- **Quota use.** The source of truth is the metadata group. The leader writes a bucket's usage to `fleet` when it
  changes, at most once an hour, because Turso caps the rows written per month. A repeat is harmless because of the hour
  in the row's key. The next hour resumes it; the rows are a copy.
- **A database moves or its tokens rotate.** The source of truth is AzCtl's signed endpoints document. The steps are the
  steps above. A repeat is harmless because of the document's epoch. AzCtl resumes it; nodes pass the document on.

Every new flow fills in these five items here before it is built: the flow, its source of truth, its steps, what makes a
repeat harmless, and who resumes it.

### 4.2 Connections: Turso or plain libsql

Each database's descriptor, inside the signed endpoints document (JSON):

```json
{
  "ctl": {
    "type": "libsql",
    "url": "libsql://ctl.example.net",
    "auth": { "bearer": "<sealed to this node>" },
    "roots": "turso",
    "fallback": [
      { "url": "libsql://ctl-b.example.net", "auth": { "bearer": "<sealed to this node>" }, "roots": "system" }
    ]
  }
}
```

- The field `type` is `libsql`[^libsql], with `turso`[^turso] and `sqld` as presets of it, or `node-local` on a
  one-machine home cluster (2.21). The field `url` is `libsql://` or `https://host:port`.
- The field `auth` is a Turso or sqld JSON Web Token (JWT)[^json-web-token] (`bearer`[^bearer-token]), or `basic` with
  user and password.
- The field `roots` sets the TLS roots[^root-certificates]: `system`, `turso`, a CA (certificate authority) file, or a
  pinned hash.
- The code speaks Hrana[^hrana] with a bearer token and is tested against sqld. The work is configuration:
  - `control_url` leaves the compile-time default;
  - there is one descriptor per database;
  - the TLS roots become an option;
  - basic auth depends on the sqld version (check).

  One sqld can host all eight databases as namespaces.
- **The signed endpoints document** (`azlin-endpoints-v1`) is one text for each server. It has exactly the databases
  that this server may open, each with its primary, up to four fallbacks that it only reads, and a token for each
  address. A token is sealed[^sealed-box] to this server for this address, so nobody can move it into another document. It is signed with the map key and passed between nodes like the map. A node that
  cannot reach its database asks a peer for the newest one; an unsigned answer cannot redirect it. Rotating and moving
  databases: 4.1.
- **A standby copy of every control database** (Turso must never be able to lock Azlin out):
  - A small machine outside the cluster and outside Turso (the health prober's, 4.1, or a VM at another provider) keeps
    a copy of each of the eight databases, pulling Turso's changes about every minute (est.) (a libSQL embedded
    replica[^embedded-replica] per database, check), plus daily snapshots[^snapshot].
  - It serves the copies with a pinned sqld build whose file functions are switched off (check). While Turso works, no
    node holds a token for the copies.
  - When Turso locks Azlin out or fails for hours, `azctl db failover`[^failover] makes the copies the primaries: AzCtl
    signs an endpoints document naming them, with new tokens sealed to each node, and nodes switch through the usual
    flow over `wg0`[^wireguard] (4.1). At most the last minute of control-data writes is lost; the metadata group
    (accounts, files) does not live in Turso and is untouched.
  - After a failover nothing is lost silently: AzCtl keeps its own writes of the last hour and re-applies those the copy
    missed, nodes send their rows again (they are idempotent[^idempotent]), and the payments service re-submits from the
    providers' events (4.1, flows across databases).
  - Moving back, or on to another provider, is `azctl db move`.
- **Backup**: `ctl`, `ops`, `accounts` and `biz` (the daily encrypted export, 2.16), plus the metadata group's
  Raft[^raft] snapshots (already in the off-site copy). `rel` is rebuilt; `fleet`, `tele` and `bulk` are disposable.

### 4.3 Metrics: compute, storage, network (one row per node per minute)

**Proposal**: one `node_stats` row per node per minute in `tele`, written with the existing heartbeat[^heartbeat] batch,
from counters the kernel and endpoint keep anyway. It adds **no per-packet or per-request work**.
- **How it stays off the request path** (1.4 rules 6, 7): the endpoint's and the store's counters are
  atomics[^atomic-counter] in memory, and the kernel's are read from `/proc`[^procfs]. One task wakes each minute, reads
  them, and writes the minute's row together with the heartbeat in one batch. A failed write is dropped and counted
  (4.1); nothing waits for `tele`.

The columns of the row, each with its source and what it is for:
- **Link speed; receive (rx) and transmit (tx) bytes; the busiest second (rx, tx); drops** come from `/proc/net/dev` and
  the XDP[^xdp] counters, and show network headroom.
- **Active clients** come from the endpoint's connection count; they are the real load measure.
- **`conn_mem`** (the connection buffers against their budget, and memory per connection) comes from noq's counters,
  and **`udp_rcvbuf_drops`** from `Udp: RcvbufErrors` in `/proc/net/snmp`. They show the connection cap and budget of
  2.5 in production, and a socket queue that is too small (2.8).
- **`cpu_busy` (average and busiest second), `cpu_hot_core`, `cpu_softirq` and `cpu_iowait`** come from `/proc/stat`;
  they answer: CPU-bound? one hot QUIC[^quic] core? floods?
- **`cpu_pressure`** comes from `/proc/pressure/cpu` some avg60[^psi] and shows work waiting for CPU.
- **`disk_busy` per disk, max of the minute** comes from `/proc/diskstats` and shows hard disk drive (HDD) saturation,
  the usual first limit.
- **`roles`** comes from the map: storage, seed.

Further metric rules:
- **Rollups**: `node_rollups` has an hourly series (90 days) and a daily series (forever) of the busiest hour's peaks.
- **Privacy**: the metrics are kept per node only, never per account or IP.
- **Fair share, not a cap**: above ~80 % link load the accounts above their fair share are paced, heaviest first; below
  it nobody is limited (3.8).
- **Alerts** (raised by the watcher):
  - `net-headroom-plan` fires when the peak-hour p95[^percentile] is above 60 % of the link on 7 of 14 days; the action
    is to order servers or links within weeks.
  - `net-headroom-low` fires when the load is above 80 % for 3 days; the capacity gate then closes new signups.
  - `cpu-headroom-plan` fires when the busiest-hour CPU is above 70 % on 7 of 14 days.
  - `disk-busy-plan` fires when a disk is above 80 % busy in the busiest hour.

**Forecasts, up and down**:
- **What is forecast**, each against its threshold:
  - **Stored bytes per storage class** are compared with the fill rule: 70 % (fill the free bays, or order), 75 % (never
    past) (2.18).
  - **Sold quota** is compared with the sell limit (the capacity gate).
  - **Peak-hour network p95, busiest-hour CPU and disk busy** are compared with 60 %, 70 % and 80 % (the alerts above).
  - **A metadata group's peak requests** are compared with a third of its measured capacity (2.4).
  - **The voters' solid-state drives (SSDs) (Raft[^raft] log, snapshots, indexes)** are compared with 70 %.
  - **`watch` connections per node** are compared with 70 % of the limit (2.5).
  - **The off-site copy's space** is compared with 80 %.
  - **Each control database's size, and the rows written this month** are compared with 70 % of the provider's limits.
- **How**: one point per resource per day. A least-squares trend[^least-squares] is fitted over the last 7 days and over
  the last 28 days, and the steeper of the two is used. Days left = (threshold - now) ÷ trend.
- **Lead time** is how long adding capacity takes. It is the sum of:
  - the provider type's delivery time (a field of the type: hours for a cloud server, days for a dedicated one);
  - the burn-in[^burn-in] (measured, 2.14);
  - the backfill[^backfill] that `azctl map plan` estimates;
  - a week's margin.

  SSDs, links and the control databases have lead times of their own.
- **Alerts**:
  - `capacity-plan` (a notice) when the days left fall under twice the lead time. For example: "Storage: 71 % full,
    +0.4 % a day (28-day trend); 75 % in 10 days. A new server takes 9 days (delivery 3, burn-in 2, backfill 4). Plan
    the order this week."
  - `capacity-order` (a notification on desktop and phone, at the top of the daily report) when the days left fall under
    the lead time: "Order now."
  - Never a page. The capacity gate protects existing users if growth outruns it: new signups close, and existing
    accounts keep working.
- **Down**: `capacity-surplus` (a notice) appears when, with one server removed, every resource stays below its
  threshold for the next 90 days of trend and every placement rule still holds.
  - AzCtl names the server: the one whose contract renews first, or the one with the oldest disks.
  - It names the date by which notice must be given (the provider type's notice period) and the backfill a drain would
    cost (`azctl map plan`).
  - Draining is never automatic.
- **Acting**:
  - Where the provider type has an ordering API, AzCtl prepares the order with its `node.json` and join code.
  - The operator approves the spending with Touch ID, and the server then follows 2.2 (burn-in, approval, map
    epoch[^epoch]).
  - Without an API, the alert opens the guided steps.
  - Nothing spends money or moves data without the operator.
- The watcher computes the forecasts once a day into `tele` (`capacity_forecast`). AzCtl's capacity page draws each
  resource with its trend and the date it reaches its threshold. The same engine serves any pool of servers AzCtl
  provisions.

**What to upgrade**:
- Placement spreads write modes a and c (2.6), and mode b goes to the nearest node, so adding servers adds bandwidth.
- A 12-HDD server writes about 1.9 GB/s (est.) across its disks (a sum of sequential rates, to be measured). At 1.5x
  that absorbs ~10 Gbit/s of uploads, so a 100G NIC[^nic] on an HDD box buys nothing for uploads.
- 25G helps reads and repair; 100G needs an SSD tier.
- The usual order: more servers, then 25G, then a fast tier.
- A rough feel (est.): 1,000 users, 5 % active at peak, at 40 Mbit/s each is about 2 Gbit/s. A few gigabit power users
  are what fill a 10G node.

---

## 5. Storage layer: the data model

It covers every competitor storage feature, and all of it is built: no stub tables, fields or verbs. Nothing is in
production, so it replaces today's formats without migrations; a later change would mean re-encrypting stored data.
It extends what exists:
- `azul-storage`'s crypto: drive key, file keys, share keys, member wraps, drops, Shamir
  contacts[^shamir-secret-sharing] (designed);
- its encrypted metadata repository (`meta/`, the walgit layout);
- packing aligned to data shards[^erasure-coding];
- `azlin-contract` 3;
- `azlin-proto` credentials (`creds.rs`).

### 5.1 Principles

1. **The server stays content-blind.** It stores sealed objects[^sealed-object] under random or keyed names and
   enforces who may touch what. It also keeps retention and locks, gives each space a compare-and-swap[^cas]
   register and an append log, and pushes change events. Trees, versions, the chunk index, shares and display names
   live in the client's encrypted repository.
2. **A space is the unit of keys, membership, policy and sync.** An account owns spaces; a personal account is one
   member with one root space.
3. **One model for personal, family, team and business.** Kinds differ only in policy defaults and
   entitlements[^entitlement].
4. **Authority is a signature[^digital-signature], never a row** (rule 7).
5. **Revocation is immediate at the server and forward-only in cryptography.**
6. **Every format is versioned and extensible**: deterministic Concise Binary Object Representation (CBOR)[^cbor] (RFC
   8949 §4.2), unknown fields are ignored, and must-understand fields are listed in `crit`. A signed
   paper (5.11) is the exception: it is refused when it has a field that the reader does not know, in what is signed
   and around it. *Example:* a newer credential says "for this space only". An older server that skipped the field
   would open all spaces.
7. **Nothing app-specific**: apps get generic capabilities[^capability], member kinds, record types and log ops.
8. **Derived data is content**: captions, embeddings[^embedding] and optical character recognition (OCR) text are
   computed on devices, sealed with space keys and synced like files (5.16).
9. **What a server must see in memory never reaches a disk** (5.15).
10. **Everything is end-to-end encrypted[^end-to-end-encryption].** Plain (unencrypted) spaces and drives are dropped.

### 5.2 The model

```mermaid
erDiagram
  ACCOUNT ||--|{ MEMBER : has
  MEMBER ||--|{ DEVICE : uses
  ACCOUNT ||--o{ GROUP : "is organised in"
  GROUP ||--o{ MEMBER : contains
  ACCOUNT ||--|{ SPACE : owns
  SPACE ||--o{ GRANT : "is shared through"
  MEMBER ||--o{ GRANT : receives
  GROUP ||--o{ GRANT : receives
  ACCOUNT ||--o{ LOG_ENTRY : "is governed by"
  SPACE ||--o{ CHAIN_ENTRY : "membership of"
  SPACE ||--o{ LINK : publishes
  SPACE ||--o{ REQUEST : "collects through"
  SPACE ||--o{ OBJECT : stores
  OBJECT ||--o{ LOCK : "may carry"
```

- **Account**: the billing and admin unit; its kinds are `personal`, `family`, `team` and `business`.
- **Member**: a person or an app principal[^principal] (`kind`), with a member key.
- **Device**: one installation, with its own keys.
- **Group**: a set of members; groups nest (departments).
- **Space**: the key scope, membership scope and sync root; it is the prefix `s/<space>/` of a bucket[^bucket].
- **Grant**: a member's or group's role on a space, possibly a member of another account.
- **Log entry**: a signed change to the account: members, devices, roles, groups, policies, delegations.
- **Chain entry**: a signed change to one space's membership.
- **Link**: a public read capability on chosen objects.
- **Request**: a public write-only capability into a space: file requests, mail ingress, notices.
- **Lock**: a retention or legal hold[^legal-hold].

**Where it lives**:
- **File names, folders, versions, the chunk index and display names** live in the space repository, in the bucket.
  Devices write them. The server cannot read them (they are sealed).
- **File contents, previews and derived records** live in packs, in the bucket. Devices write them. The server cannot
  read them (they are sealed).
- **All key wraps[^key-wrap]** (member, group, space epochs[^epoch], escrow[^key-escrow]) live in `reg_wrap` in the
  registry. Devices write them. The server stores opaque envelopes.
- **Who may do what** (accounts, members, devices, groups, grants, policy) lives in the registry (`meta.db`). It is
  written by replay of signed log entries, chain entries and entitlements[^entitlement]. The server reads it, because it
  enforces it.
- **Links, requests, locks and revocations** live in the registry. Devices, admins and operator holds write them. The
  server reads them.
- **Objects, versions, retention, compare-and-swap (CAS)[^cas] heads and append logs** live in `meta.db`. Nodes write
  them. The server reads them at object level only.
- **Price ladders, takedowns and legal holds from authority requests** live in `ctl`. AzCtl writes them. The server
  reads them.

### 5.3 Registry: accounts, members, devices

All tables are in `meta.db`, the metadata group's one state file (2.16), so one transaction covers each applied batch.
Raft[^raft] applies one batch at a time, so registry and object writes never contend. **Times are day starts** except
where a column says otherwise; the R3 schema gate checks it.

**`reg_account`** has these columns:
- `account_id`: contract 4 aliases today's `DriveId`.
- `kind`: personal, family, team or business.
- `meta_group`: which metadata group holds the account (one today).
- `region`: data residency; null = cluster default.
- `state`: writable, read-only, locked, deleting (the 14-day cool-off, 5.17) or archived.
- `ban_until`: an operator ban (abuse, a court order): refresh refuses until then; set with `azctl account ban`.
- `links_disabled`: public (`anyone`) links paused after reports from five devices in 30 days (3.9), until the operator
  switches them back on.
- `opaque_setup`: the account's own OPAQUE[^opaque] server setup (its OPRF[^oprf] seed and key pair), sealed to the
  voters like the credential key; it moves with the account and is in every snapshot (5.12).
- `entitlement`: the latest entitlement[^entitlement], signed by the payments key.
- `quota_bytes` and `seats`: from the entitlement.
- `policy` and `policy_epoch`: the account policy (5.10); a new epoch[^epoch] invalidates credentials.
- `genesis_hash`: the hash of the log's first entry: the account's pin[^genesis-entry] (8.4).
- `audit_pub` and `escrow_pub`: the team's audit and escrow[^key-escrow] public keys.
- `min_client`: a workspace minimum app version on top of the global one (`client_too_old`).

**`reg_member`** has these columns:
- `account_id`, `member_id` (pseudonymous) and `kind` (`person` or `app`).
- `role` (owner, admin, group_admin, helpdesk, member or guest) and `admin_scope` (a group subtree, for group admins and
  helpdesk).
- `managed`: a boolean meaning the member is escrow-recoverable; the business default is true.
- `state`: pending, invited, active, suspended or removed.
- The member's public keys, always for two algorithms together: `sig_pub` (the signing key: Ed25519[^ed25519] and
  ML-DSA-87[^ml-dsa]), `kem_pub` (the key that wraps are sealed to: P-384 and ML-KEM-1024[^ml-kem]) and `key_suite`
  (which suite of `azul-crypto` the two belong to, suite 3 today; 5.5). A signature with only one of its two halves is
  refused.
- `quota_cap`, `log_seq`, `added_at` and `removed_at`.
- For `kind = app`: `app_name`, `scopes`, `expires_at` and `attestation_policy`.

**`reg_device`** has these columns:
- `device_id`, `account_id` and `member_id`: ids.
- `key_suite`, `kem_pub` and `sig_pub`: the device's public keys, as for a member (software keys wrapped[^key-wrap] by
  a hardware P-256[^p-256] key, 7.4).
- `hardware_key`: the public half of a second signing key that never leaves a security chip of the device, with its kind
  (P-256 today) and the chip that holds it. Empty for a device that has none. A device that has one signs `hello` and
  every refresh with it too, beside its suite 3 signature and never in place of it.
- `state`: pending (it waits), active or revoked.
- `enrolled_by`: own device, admins, the paper code, contacts or escrow.
- `hold_until` (exact time): from when on the device counts (7.5).
- `evidence`: the kind of device evidence, a mobile device management (MDM)[^mdm] certificate tied to the inventory.
- `label_sealed`: the device name, sealed to the member.
- `push_sealed`: the push token[^push-token], sealed to the push relay's key.
- `p2p_id`: the iroh[^iroh] id for local area network (LAN) sync and calls.
- `wipe_requested_at`: when the signed entry that erases the device came in (5.9).
- `last_seen`: a day start.

**How a device signs in.** It signs the connection with its own key and gets a short-lived credential. A lost answer
costs nothing: it asks again. A browser has a key of its own too (6.11). A device stays in until it is taken out, by its
row or by a revocation. The leader answers from the rows as they are now, so a device that was taken out gets nothing,
also on a connection that was open before.
- **Whoever copies the key file of a computer is that computer until it is taken out.** Only a key in a security chip
  prevents that. A copy is noticed, though: a device names the credential that it got last, and the row keeps the newest
  one and the one before it. When a device names one that is older, or one whose answer had been held for lost, two
  computers have its key. That is a line for the person and no lock. A credential whose answer counts as lost opens
  nothing any more, so a copy has to ask again. Each question also says which attempt it is, and the device signs both
  numbers. So a question that arrives late, or that somebody sends a second time, changes nothing.
- With each new credential a device hears about the person's other devices: the day on which each signed in last, and
  the day of such a line. **App principals[^principal]** sign
with a scoped key pair that ends on a day. Many instances of an app, such as Worker isolates[^worker-isolate], can use it
at the same time.

**Phone extensions**: on iOS and Android the notification extension, the File Provider extension[^file-provider] and a
share extension run as processes of their own beside the app, at the same time.
- Each extension has its own narrow device sub-key, so one that is broken into can do no more than its job.
- A sub-key is scoped to its job (read one item, write one upload) and signed by the device key.
- The binding key and the sub-keys use the keychain[^keychain] class "after first unlock, this device only", so an
  extension works on a locked phone.

**`reg_wrap`** holds every opaque key wrap as `(kind, owner, recipient key id, epoch, envelope, signer)`.
The kinds are:
- `member_key`, wrapped to a device;
- `group_key`, wrapped to a member;
- `space_key`, wrapped to a member or a group;
- `escrow`, wrapped to the escrow key;
- `chain`, wrapped to the next epoch;
- `names`, wrapped to a person who is no guest: the key of the names in the team log (5.9, 5.17). An account has one for
  life, and the first entry names its id.

The server stores the wraps and never opens them. All wraps live here, not in the bucket[^bucket]. The entries of the team
log and of the member lists live in the registry too, never as shards: taking a device or a person out and making the new
key works also while no shard can be written.

**`reg_revocation`**: `subject` (device, member or credential nonce[^nonce]), `at` and `reason`. Operator-wide
revocations in `ctl` are replayed into it only when they carry the operator key's signature (4.1).

**`reg_group`**: `account_id`, `group_id`, `parent` (nesting), `kind` (team, department, project or everyone), `state` (active or archived), `ends_at` (the first day on which a project is over; to be shown, access is asked of the team log), `name_sealed`, `key_epoch`, `log_seq`. The metadata group writes it from the team log's `group_create`, `group_kind`, `group_rename`, `group_state` and `group_move` entries. The name is sealed under the account's seal key. Sibling names are unique, ignoring case. An account has at most one `everyone` group. An admin or an owner of the account makes it with a `group_kind` entry on a top-level group that has no children and no direct member. Its kind never changes. It is never renamed, moved or archived, and has no policy patch. It holds every active member who is not a guest, without a row for each of them.

**`reg_group_member`**: `account_id`, `group_id`, `member_id`, `role`, `added_by`, `added_at`, `expires_at`, `log_seq`. One row for each person or app that was put into a group by a `group_member` entry. The `role` is the role in this group: member, admin or owner. A `group_role` entry sets the role and the end day. `added_by` is the member who signed the entry. `added_at` and `expires_at` are day starts. The row holds the first day start at or after the end stamp of the entry, so it never says an end earlier than the log does. A membership counts as gone from its `expires_at` on, and the next admin device takes the row out. The end day of a project takes no row out, so a later day brings everybody back. Membership in the groups above is computed and never stored.

**`reg_group_policy`**: `account_id`, `group_id`, `patch`, `log_seq`. What a group makes stricter, set by `policy_set` on the group. The `patch` is the canonical bytes of a policy patch: the registry stores them and never reads them. The rules that hold for a group are the account policy with the patches from the top down to the group, each held to the level above it (5.10). The three group tables move with the account: its dump and its state digest hold them.

### 5.4 Spaces

**`reg_space`** has these columns:
- `space_id`, `account_id`, `bucket` and `prefix`: the prefix is `s/<space_id>/` of the account's bucket[^bucket] for
  its region.
- `kind`: `root`, `shared`, `team`, `private_member` (family), `inbox`, `conversation` or `system_audit`.
- `key_epoch`: the current space key epoch[^epoch].
- `history`: `full` (joiners get the epoch chain) or `forward` (rotate on add, no chain for joiners).
- `retention_days` and `count_retained`: from the entitlement[^entitlement] and the policy.
- `lock_mode`, `lock_days` and `legal_hold`[^legal-hold]: the lock mode is none, governance or compliance (5.8).
- `region` and `quota_soft`: overrides.
- `class`: the storage class of new writes (2.10).
- `replicas` and `replication`: the replica regions, and `async` or `sync` replication (2.10).
- `created_by`, `chain_head` and `archived_at`: bookkeeping; `chain_head` is the head of the space's membership chain.

**`reg_grant`** has these columns:
- `space_id` and `kind`: `member` or `capability`[^capability] (M6).
- The grantee: a member (possibly of another account) or a group; for a capability, the hash of its secret.
- `role`: **manager, editor, viewer, uploader**, the one role vocabulary. An uploader puts files in through a file
  request that his grant names (5.12). He reads nothing, changes nothing and makes no entry; his files count when a
  manager's or an editor's device takes them in.
- `cap_bytes` and `payer`: the grantee's writes count against the grantee's own quota, capped per share by the owner.
- `source`: a chain sequence number (seq) or a share id.
- `state`, `added_at` and `removed_at`.

**A restricted sub-folder is its own space.** Packs carry no folder names, so no server-side prefix scope matches a
folder. **Folders that need independent access are spaces.** Promoting a folder later re-encrypts its chunks.

**Spaces must be cheap**, because every chat conversation and mailbox is one. A space is a registry row, a few
wraps[^key-wrap] and either a repository or only an append log (5.9). Wraps go to groups, not to each member (5.6).

**Inside a space's prefix**:

```text
s/<space>/.azlin/meta/...           the repository (walgit layout): manifest, log, packs, checkpoints
s/<space>/.azlin/shares/<id>.azs    link manifests (AZS2)
s/<space>/.azlin/drop/<request>/<id> request uploads (AZD2)
s/<space>/p/<2 hex>/<32 hex>        packs (AZP2)
```

### 5.5 Keys

```mermaid
flowchart TB
  DEV["Device keys: suite 3, classical and post-quantum together, wrapped by a hardware P-256 key"]
  REC["Ways back: the paper code, two contacts"]
  MEM["Member key: one per person per account"]
  ESC["Escrow key: managed members only, threshold"]
  GRP["Group key, per epoch"]
  SPK["Space key, epoch n"]
  OLD["Space key, epoch n-1"]
  SEAL["K_seal: repository, pack trailers, pointers"]
  CHK["K_chunk: chunk ids and keys, per dedup epoch"]
  DROP["Request keys: write-only inboxes"]
  SHARE["Share key: one link's manifest"]
  DEV --> MEM
  REC --> MEM
  ESC -. "opens, by threshold" .-> MEM
  MEM --> GRP
  MEM --> SPK
  GRP --> SPK
  SPK -- "epoch chain" --> OLD
  SPK --> SEAL
  SPK --> CHK
  SEAL --> DROP
  SHARE --> CHK
```

- **Device keys** sign log entries and receive wraps[^key-wrap]. They are software keys of suite 3
  (Ed25519[^ed25519] and ML-DSA-87[^ml-dsa] to sign, P-384 and ML-KEM-1024[^ml-kem] to receive) wrapped by a **hardware
  P-256 binding key**[^p-256]. P-256 is the only curve the Secure
  Enclave[^secure-enclave], TPMs[^tpm] and StrongBox[^strongbox] all hold. A copied keychain[^keychain] item opens
  nothing.
- **Member key**: one pair of suite 3 keys (signing and receiving) per person per account, wrapped to each of the
  person's devices. Adding a device wraps one key, not every space. Different accounts use different member keys, so two
  accounts cannot be linked by a device key. Each new key of a person opens the one before it (`older`), so what was
  sealed to an old key stays readable. The key of a managed person is wrapped to her company as well, or no key is made.
- **Group key**, per epoch[^epoch]: wrapped to each member of the group. Spaces granted to a group wrap their key to the
  group key (removal cost: 5.6). An MLS-style tree (MLS stands for Messaging Layer Security[^mls]) can come later behind
  the same envelope. The team log names each group key by its public half (`group_rekey`). Keys of a group are not
  chained: the newest key of each space is wrapped to the newest key of the group, and the older keys of the space hang
  on that one.
- **Space key**, per epoch. BLAKE3[^blake3] `derive_key` with separate contexts gives `K_seal` and `K_chunk` (5.7).
- **Rotation**[^key-rotation]: a new epoch key, wrapped only to the remaining members and groups, plus the chain wrap
  (epoch n wrapped under epoch n+1). Every envelope says whose key is inside, its number and its id. This text is signed
  and bound into the seal: `person`, `older-person`, `group`, `space` or `older-space`, then `/<id>/<n>/<id of the key>`,
  and `names/<account>/1/<id of the key>`. So an envelope of key 1 never passes as key 2.
- **Epochs must be authorized**: an epoch counts only if a signed `space_rekey` (or `space_create`) chain entry from an
  authorized device commits to its key id. Envelopes carry the signer. Clients reject every other epoch. Otherwise a
  removed member, who knows epoch n, plus any writer could plant an epoch n+1 they also know.
- **Dedup[^deduplication] key epochs**: `K_chunk` rotates only on an explicit "re-key space", not at every removal. The
  remaining risk: a removed member colluding with the operator could confirm guesses about new content.
- **Ways back**: the paper code and two contacts together. 7.5 says who wins and how long each one waits.
  - **Each way has a secret of its own.** Two key pairs are made from it, one for signing and one for receiving, and
    their public halves stand in the team log (`recovery_set`, always the whole list). The contacts'
    shares[^shamir-secret-sharing] give back a secret of the contacts and not the paper code.
  - The newest member key is wrapped to each way. When the member key changes, the new one is wrapped to every way
    without asking for the code, and a change that leaves out a way is refused.
  - The first set comes with the first entry of the account or with `member_join`, so nobody is without a way back. At
    setup the app checks that the paper code was written down by asking for 4 of its 5 groups.
  - In a new set each way is new or stays exactly as it is, and at least one is new or gone. So whoever makes a new
    paper need not visit the two contacts again.
  - A new set takes the place of the old one in one step, wraps and all. From then on an old code that is not in it
    opens and signs nothing. When somebody else may have the old code, the member key and the keys of all spaces that it opens are due
    (5.6) at the moment in which the new set counts.
  - **A passkey[^passkey] that Apple or Google keeps is no way back.** It opens with the phone's PIN, so a thief with
    the phone would stand as high as the owner of the paper. It stays the sign that a person is there (5.9).
- **The old wrap goes last.** Nothing that wraps a key of a person, a group, a device or a way back is deleted before
  the next wrap is stored and named by an entry that counts.
- **Escrow**: section 7.6.
- **Envelope v2** (every wrap) has these fields:
  - `v`: 2.
  - `alg`: 1 X25519 sealed box[^sealed-box]; 2 X25519 + ML-KEM-768[^ml-kem] hybrid; 3 Argon2id[^argon2id] passphrase;
    4 PRF; 5 Shamir share; 6 sealed to an attested key[^attestation] (`evidence`, `policy`); 7 threshold escrow.
  - `rcpt`: BLAKE3 of the recipient's public key.
  - `epk` and `kem_ct`: the ephemeral X25519 key and the ML-KEM ciphertext[^ciphertext].
  - `nonce` and `ct`: the nonce[^nonce] and ciphertext of XChaCha20-Poly1305[^xchacha20-poly1305].
  - `ctx`: what is wrapped (`space/<id>/epoch/<n>`); it is also the associated data[^aead].
  - `signer` and `sig`: the wrapping device and its signature.
- **Every Transport Layer Security (TLS)[^tls] connection offers post-quantum[^post-quantum] key exchange first.** This
  is the rule. It is on in some places today and not in others. State of 2026-12-10:
  - **On by default now: the HTTPS clients of the apps.** The Azul HTTP client, the bridge, the mail core, the AzDrive
    command line and routing use `rustls-rustcrypto-azul` with `provider_hybrid()`. That provider offers
    SecP384r1MLKEM1024 first, then X25519MLKEM768[^hybrid-key-exchange], then the classical groups. A server without a
    hybrid group still gets a classical exchange. The phone client is the same code. Its ClientHello carries one
    1,665-byte key share, so it is about 2 KB.
  - **The strong lane** is the suite table of `azul-crypto`. Suite 3 (P-384 and ML-KEM-1024, with Ed25519 and
    ML-DSA-87) is its default. Call sites that still write an older format are the rows of its allow-list. Suite 4 adds
    FrodoKEM-1344 and SLH-DSA for the roots. Suite 5 (X25519 and ML-KEM-1024) is the sealed mail drop. Suite 2 (X25519
    and ML-KEM-768, the TLS group X25519MLKEM768) is the compatibility lane. It is used only for a named peer that
    cannot do better, through a rule that is visible, logged and ends after 90 days.
  - **No classical fallback** is possible with `provider_post_quantum_only()`. `azul_crypto::tls_groups` computes the
    group list per peer. No caller applies it yet.
  - **Not on yet.** QUIC and iroh use the `ring` provider, which has no ML-KEM. The node TLS of `iso` uses
    rustls[^rustls] with aws-lc-rs[^aws-lc-rs] but without `prefer-post-quantum`: X25519 first, X25519MLKEM768 last.
    The per-target test that asserts the negotiated group does not exist. The browser build (6.11) and the
    WASIX[^wasix] ingress need a rustls provider with a pure-Rust ML-KEM, because aws-lc-rs does not build for
    wasm32[^webassembly]. `rustls-rustcrypto-azul` is such a provider.
  - **Planned, no code:** WireGuard[^wireguard] between nodes with ML-KEM preshared keys[^preshared-key] (3.6).
  - **Target:** the hybrid groups first on every connection: client to node (QUIC[^quic], TLS 1.3, from every
    target), node to database (HTTPS, if the server supports it; otherwise classical), the push relay, `pay.azlin.io`
    and the services. A test asserts the negotiated group on every build target. The crates stay under
    cargo-vet[^cargo-vet].

### 5.6 What a removal costs

- With group keys, a removal costs one new group-key epoch[^epoch] wrapped[^key-wrap] to the remaining members, plus one
  new epoch per affected space wrapped to the new group key: members + spaces wraps. All of them are small `reg_wrap`
  rows, not objects.
- A key agent (7.6) or any device of somebody who may make the key does this work: the one that took the person out at
  once, another one after a random wait of up to ten minutes. It goes by lists whose end the servers signed at most ten
  minutes ago. Whoever misses a key gets it later with `keys_add`: the server names him, and the device seals only to
  people whom its own lists name.
- **The removal works at once, the new key follows.** From the moment the nodes have the removal they refuse every write
  of that person, whatever key it is sealed with.
- **When a new key is due.** Whenever somebody who has the key loses the right to read or the right to write: he is
  removed, his role ends, an editor becomes a viewer, his membership of a group ends on its day, or a project that he
  is in comes to its end day (7.2). A device that is taken out has the key as well, also when its member goes on with
  another one.
  - A node cannot make a key, the device that takes somebody out may be switched off right after that, and on an end day
    no entry comes at all. So the devices of the managers and the key agent compare the lists with the newest key
    whenever they have read them: the member list of the space, the log of the team, and the days that are over.
  - Example: Bob leaves the team. Three spaces gave him a role, one of them through the group "sales". Each of the three
    needs a new key, and a space that he had no right in does not.
- **What a new key says.** Somebody who was taken out keeps the old key. With the help of a server he could show the
  others an entry of a space's log (5.9) that looks as if it came from before the removal. So a `space_rekey` names two
  more things: the last entry of the log that its author had seen, and how far the author had read the team log. An entry
  after the named one counts only when whoever made it still had the right to write when the key changed.
  - Whoever makes the key names the newest entry that he sees. The named entry need not be the newest one any more when
    the key arrives, so a space where somebody writes all the time gets its new key too. A node sends the key back when
    a later entry would not count with it, because that one was honest work and every device has taken it. It asks what
    the devices ask: may the author write now, and could he at the place and at the time that the key gets. It also
    sends the key back when it does not remember any more who wrote the entries after the named one.
  - **Changes that were seen only after the removal are shown to the managers.** They can be honest work that came late,
    or were made after the removal with the help of a hacked server, and nobody can tell the two apart. The key does not
    wait for an answer. The window says "Bob's last changes: 3 files, seen only after he was removed", with a button
    that sets them back. That is an ordinary new entry. Where old entries were deleted already, the window says from
    which entry on the list is complete.
  - Nodes and devices refuse a new key whose place in the team log lies before the removal of somebody who had a right in
    the space. The author reads the team log again and signs the key anew.
  - **The new key closes every conversation too.** It names, for each log of the space that got a record since the last
    new key, its end: number and running hash (5.13). A space can have 20,000 logs, so these ends stand in a table
    beside the entry, signed by the metadata group, and the entry names the table's hash.
  - After the new key a head below the named entry is refused.
  - A later key names the same entry again or a newer one. After a restore the entry can be gone: key 2 names entry 100,
    and the copy ends with entry 90. The next key then names 100 once more, so a removal need not wait until somebody
    writes. It loses nothing, because the first entry after the restore has a number above 100.

### 5.7 Content: chunks, packs, delta sync

Everything below runs on the client.

**The pipeline per file**:
1. A whole-file transform runs first (exists: JPEG, PDF, Office through azlin-compress/preflate[^preflate]).
2. **FastCDC**[^fastcdc] cuts the transformed stream into content-defined chunks[^content-defined-chunking] (average
   1 MiB[^mib], minimum 256 KiB, maximum 4 MiB; a file under 256 KiB is one chunk).
3. Each chunk is compressed with zstd[^zstd] when that saves 5 % (the existing rule).
4. Each chunk is encrypted.
5. The chunks are packed into 4 MiB packs aligned to data shards[^erasure-coding].

**Chunk (AZL2)**:
- The chunk's full hash is `full = keyed-BLAKE3(K_chunk, plaintext)`[^blake3].
- Its id and key derive from it: `chunk_id = derive_key("azlin chunk id v1", full)[0..16]` and
  `chunk_key = derive_key("azlin chunk key v1", full)`. Separate contexts mean the id reveals nothing of the key
  input.
- The chunk is encrypted with XChaCha20-Poly1305[^xchacha20-poly1305] under `chunk_key` with a **synthetic
  nonce**[^nonce]: `nonce = keyed-BLAKE3(chunk_key, codec || stored bytes)[0..24]`. Associated data:
  `"AZL2" || space_id || chunk_id || codec`[^aead].
  - A zero nonce would reuse the keystream: the compressed bytes differ between devices and recompression passes (the
    codec[^codec] is chosen by a time budget), while the key stays the same.
- Equal chunks in one space are stored once. Ids differ between spaces, so the server cannot tell whether two accounts
  hold the same file.
- **AZL1 is dropped.**

**Pack (AZP2)**: a short header and the chunks, then a trailer sealed with `K_seal` listing `(chunk_id, offset,
length)`. The server sees an opaque 4 MiB object, and a lost chunk index can be rebuilt from the trailers.
- The last pack of an upload is padded to a size bucket (5.15, M4).
- Pack classes: `content`, `derived`, `repository`.

**Pointer v2** (one per file version, in the repository) has these fields:
- `v`, `size`, `mtime`, `mode` and the `blake3` of the original.
- `transform` and its parameters.
- `chunks`: `(full hash, raw length, pack, offset, stored length)`, or a chunk-list object for huge files.
- `author_device`. A pointer has no signature. The entry of the space's log that brought the version is signed, and it
  lists the version (5.9).
- `previews`: `(kind, w, h, chunk refs)`.
- `streams` (renditions in the style of HTTP Live Streaming (HLS)[^hls]), `xattrs`[^xattr] and `labels`.
- `derived`: `(extractor, model_id, model_version, record ref)`.
- `created_at`.

**The chunk index** lives in the repository: `chunk_id -> (pack, offset, stored length)`, plus each pack's
ciphertext[^ciphertext] BLAKE3 (the same hash the store keeps as the stripe's, and the pack's name between devices,
5.13), sharded by id prefix (one shard until an index grows past a size threshold). Deduplication[^deduplication] is a
local lookup with no server round trip.

**Garbage collection is the client's**, and **only what is free may go**:
- Live chunks are every chunk referenced by any version inside retention or under a lock.
- Packs below 50 % live are repacked. The old pack goes only when enough servers have signed a receipt for the new one
  (2.5).
- **The node knows what is needed, without opening anything.** `head_set` says openly which packs the new state needs
  and which it frees, a link names its objects, and a tidied conversation names its packs (5.13). A deletion of
  something that is needed is refused, with the word who needs it. So a laptop that was asleep for two weeks deletes
  nothing that is used again.
- What no head, link or record has ever named goes after 14 days at the earliest: it can belong to a head that is still
  on its way.
- **A deletion is a signed record** in the log of orders of the space (5.8), and names each object with its hash. A
  manager sees who deleted what, and `object_restore` brings it back as long as it is kept.
- Two devices that tidy up at once need no lock: one of them loses at `head_set`, and its packs are deleted later.
- Server retention keeps a wrongly deleted pack recoverable, and the server refuses deletes a lock forbids.

The server has no `has_chunks` verb and keeps no chunk reference counts: they would show which chunks make up which
file.

**Versions and trash cost only their changed chunks.** History stays in the repository. Trash and the 90-day versions do
not count towards quota.

```mermaid
sequenceDiagram
  autonumber
  participant D as Device
  participant R as Local copy of the repository
  participant N as Nodes
  participant H as Space head register
  participant O as Other devices
  D->>D: transform, FastCDC, chunk ids under K_chunk
  D->>R: look the ids up in the chunk index
  R-->>D: the new ones
  D->>N: packs of the new chunks, mode a, b or c
  N-->>D: signed receipts
  D->>N: repository pack with the pointers, and the signed log entry
  D->>H: head_set with the expected version
  H-->>D: ok, or conflict: merge and retry
  H-->>O: watch event head_changed
  O->>N: fetch the log entry and only the missing packs
```

### 5.8 Durability: retention, locks, residency, integrity

- **Retention** per space comes from the entitlement[^entitlement]: 14, 60, 90 or 365 days. Overwritten and deleted
  objects stay recoverable that long, and "restore as of" exists. `count_retained` keeps the quota rule.
- **Who shortens a protection signs for it.** Two places, by what it is about:
  - **How long old versions stay, and the rule for new objects** (`keep_set`) stands in the member list of the space,
    signed by a manager. Everybody in the space reads it.
  - **A lock on single objects, its end, a hold, erasing and every deletion** stand in the **log of orders** of the
    space, a log like every other (5.13). Its managers and the admins of the account read it. Everybody else learns from
    `lock_get` until when something is locked and that a hold lies on it, and not why.
  - What protects longer counts at once. What cannot be taken back needs a person (5.9), waits 48 hours, and any other
    manager can stop it: a shorter time, a lower lock, the end of a hold, every compliance lock, and erasing. No app
    signs any of these.
  - **An order to erase needs its author until the end.** It counts after the 48 hours only when whoever gave it could
    still give it at that moment. Example: a manager orders that every file goes, and the next day an owner takes him out
    or makes him a reader. Then the order ends without effect, the files are back where they were, and the log of orders
    says so. Nobody has to find the order in time. The other orders in this list count as they were given.
  - When the storage comes back from a copy, the 48 hours of every order that waits begin again. The word that stopped
    it can be younger than the copy.
  - A compliance lock lasts at most 3,650 days.
- **Erase** takes named objects out at once, also from the history, and after the 48 hours they are gone. It is the one
  exception to "only what is free may go" (5.7). Other files of the same pack are packed anew before the order is
  signed. A hold and a lock that the law asks for win.
- **Locks**:
  - `lock_mode` and `lock_days` give each new object `retain_until`. The compare-and-swap (CAS)[^cas]
    register keeps every version under a lock.
  - **Governance**: a manager may shorten the lock, as above. **Compliance**: nobody may, the operator
    included.
  - **Legal hold**[^legal-hold] (space or object): set by admins, or by the operator from an authority request (`ctl`
    into the registry).
  - Nodes refuse deletes and overwrites; the client's prune sees `locked`.
  - (open question: what a compliance lock means for an unpaid account.)
- **Residency**[^data-residency]: `region` on account and space. One bucket[^bucket] per region; placement by datacenter
  and `bucket move` exist.
- **Integrity**: `object_verify` returns, per object, whether its shards[^erasure-coding] are healthy, its last
  scrub[^scrub] and its receipts. Clients may verify samples by ranged reads.

### 5.9 The team log and the space chains

**The team log** carries **account-level ops only**. It is append-only and hash-chained[^hash-chain], in the registry,
and the metadata group replays it in order. The log is also the admin audit trail.

- **Size**: only account-level changes go in (members, devices, roles, groups, policies, delegations). Chat and
  per-space churn live in the space chains. A company of 1,000 people writes a few thousand entries a year, a few
  hundred bytes each in Concise Binary Object Representation (CBOR)[^cbor] (est.).
- **Speed**: the metadata group applies each entry once, as it arrives, into the registry's tables. Requests read those
  tables; nothing replays the log on the request path.
- **Checkpoints**: every 1,000 entries, and monthly, the group records a checkpoint (the log's head and a hash of the
  registry state it produced). A new device verifies from the latest checkpoint whose entries it can check, not from
  the account's first entry.
- **Compression**: entries are deterministic CBOR; closed segments are kept zstd[^zstd]-compressed in the registry and
  the off-site copy.
- **Against tampering**: in a hash-chained log, nobody who writes the database or a node can drop, reorder or invent a
  change without every device noticing.
  - Every entry is signed by a device whose role allows it, with a quorum[^quorum] where policy asks. In a recovery a
    way back signs (7.5).
  - Each device remembers the newest head it has seen and refuses an older one, so history cannot be rolled back.
  - Two different entries at the same position are a fork, refused and alarmed.
  - A server could still withhold newer entries from one device, which would keep wrapping[^key-wrap] keys to a removed
    member. So a device wraps a key only after it holds a head that the metadata group signed at most 10 minutes (est.)
    before (`team_log_get` returns one). Devices of one account also exchange the heads they have seen whenever they
    meet peer to peer (local area network (LAN) sync, calls), so a hidden removal shows quickly.
- **Against corruption**:
  - The registry is replicated by Raft[^raft] on three or five voters and checksummed; snapshots[^snapshot] also go into
    the off-site copy.
  - An entry that fails its hash or signature check is fetched again from another voter.
  - Every device keeps the part of the chain it verified. Because the chain authenticates itself, any copy can restore
    it.

**Entry fields**:
- `v`, `account`, `seq` (sequence number), `prev` and `at`: the chain.
- `signer`: a device, a key named by `delegate`, the payments service's key, or a way back of a member (7.5).
- `op` and `args`: the change; `args` is server-readable.
- `sealed`: display data (names, mail addresses), sealed with the key of the names, which only members hold (`reg_wrap`
  kind `names`; deleting it shreds them, 5.17). The names are sealed before the entry is made, and the signed entry
  carries their hash, so nobody can put another name beside an old entry. A server sees no name and, because the text is
  filled up to 128 bytes, no length of one.
- `cosigners`: further signatures, for a quorum or for a new set of ways back.
- `passkeys`[^webauthn]: passkey assertions with user verification over the entry hash.
- `signatures`: Ed25519[^ed25519] and ML-DSA-87[^ml-dsa] together (suite 3, 5.5).

One change can bring up to four entries, and all are taken or none. Example: Anna takes out her stolen phone, and the
same change brings her new member key.

**Ops and who may sign them**:
- `genesis`[^genesis-entry]: the first owner device. **The number of an account is a hash** over this device's key and
  16 random bytes, so nobody else can send the first entry of an account.
- `device_add`: the member's own device, or by the order of 7.5. It names the hash of a sealed note, which tells the new
  device how far each list and each space had come.
- `device_remove`: the member's own device, or whoever stands higher (7.5): for one device, for **all but one** ("lock
  everything but this one") or for all of a person. It counts at once. It says whether the device is to be erased.
- `device_refuse`: a device that was not let in and shall not be, by its key.
- `member_rekey` and `group_rekey`: the new key of a person, by a device of that person and by nobody else; the new key
  of a group, by whoever may take somebody out of it (5.6).
- `passkeys_set`: the passkeys that stand for a person, always the whole list.
- `recovery_set`: the ways back of a person, always the whole list (5.5, 7.5).
- `stop`: ends an entry that still waits.
- `member_invite`, `member_join`, `member_role`, `member_suspend`, `member_remove` and `member_managed`: an admin, in
  its scope (for `member_join`: the invitee).
- `group_create`, `group_kind` (team, department, project or everyone), `group_rename`, `group_state` (archive or
  restore, and the end day of a project), `group_member` (add or take out), `group_role` (the role in the group and an
  optional end day) and `group_move`: an admin of the account, or an admin or owner of the group it acts on (and so of
  every group below it). A group made by `group_create` has the kind department until a `group_kind` entry says otherwise, so the
  groups of the first log keep the rules they had. A kind must fit the group above it and the groups below it. Naming an
  admin or an owner of a group, archiving it, and setting or moving the end day of a project need an owner of that
  group. A project with an end day keeps its kind, because with another kind it would have no day. A group
  admin may put any person into a team or a project it administers. A department takes only a person who is in no
  group yet or who is in a group of the department's own subtree. A move that would make the rules of a group below
  it looser is for an admin of the account, with the policy's quorum.
- `policy_set` on a group: an admin or owner of the group. The patch must only tighten what the group inherits.
- `policy_set`, `escrow_set`[^key-escrow], `audit_key_set` and `admin_quorum_set`: an admin, with the policy's quorum.
- `escrow_open`: a quorum (7.6).
- `account_delete`: the quorum of the admins, with a wait of 14 days (5.17).
- `delegate`: an admin; it names a key and the exact ops it may sign (for example the identity service:
  `member_suspend`, pending members; the key agent: its approvals).
- `entitlement`[^entitlement]: replayed from the payments service's submission.
- `app:<name>/...`: as the app's own rules say; **stored and served, never interpreted** by storage.

The metadata group rejects an entry with a reason for a wrong `prev`, a signer without the role or scope, a missing
quorum or a bad signature. **The server enforces only what was signed**; the payments service and the operator cannot
add a member.

**When an order needs a person.** The key of a device signs without anybody at the keyboard, so a program that somebody
slipped onto a laptop can use it. A **person** is therefore a passkey of the signed list, with finger, face or PIN, over
the hash of the entry. The table of who may sign has one value for each order:
- **Never**: everything that takes away counts at once and asks nobody: a device out, a member out, a lower role, the
  end of a grant. While a lock waits, a thief works.
- **If there is one**: a new device from one's own device.
- **A person or a day**: what gives or loosens counts at once with a passkey, and without one after 24 hours, with a
  notice to the person's devices and to all admins. Examples: the role of an admin, a grant as manager or to another
  account, a looser policy, a new passkey. Taking out an admin belongs here too.
- **A person and a wait**: what cannot be taken back needs a passkey and waits, and without a passkey it is refused.
  Examples: a shorter history, an erasure (48 hours), the end of an account (14 days).
- **By the order of the ways back** (7.5): a new set of ways, and a device that somebody else lets in.

**Taking out another owner** waits 48 hours, and that owner can say no, with a device or with the paper code. The same
goes for suspending him and for a lower role. For the first 7 days a new owner, admin or manager takes out nobody who
had the role before him.

**What waits stands in the log** with the time at which it counts. Every reader works out from the signatures who may
stop it, so no server can let a stopped entry count.

**Notices come from the metadata group**, not from the acting device. Every entry emits `log_appended` (op, subject)
over `watch` and push to every admin and to the subject's devices. A `group_member` entry also notifies the devices of
the person it puts into a group or takes out, so that an app learns it without reading the log. The group enforces holds by withholding the wrap
until `hold_until` (7.5).

**Space chains**: each space has its own short signed membership chain, its member list, signed by its managers. Its
orders are `space_create`, `space_grant`, `space_revoke`, `space_rekey`, `space_history`, `keep_set` (how long old
versions stay, 5.8), `request_set` and `request_end` (file requests, 5.12), `log_end_add` (an end of a conversation that
a new key left out, 5.6) and `stop`. Members may create conversation spaces where policy allows.
The account log's policy bounds what chains may do (for example, external members only if `external_sharing` allows).

**Every entry of a member list says how far its author had read the team log.** Five rules use that place, and all
readers come to the same answer, because it depends only on signed bytes and their order:
1. The author of a change is looked up in the team log at the later of two places: the one that he names himself, and
   the highest one that an entry of the member list names up to there. Example: Bob left the group "sales" last year.
   When "sales" becomes editor of a folder today, that entry names a place at which Bob is out, so he does not write
   with it.
2. An entry that **gives** a right is refused when somebody who gets something by it lost something in between. The
   device reads on and makes the entry again. Whether an entry gives is a comparison of before and after, not the name
   of the order.
3. An entry that **takes away** is never refused because its place is old.
4. A place that does not exist is refused in every entry.
5. A new key is also due when somebody loses the right to manage through a group.

**A place** in a signed list is its number, the hash of the entry there, and the number of the newest restore that the
author knew. Whoever reads one gets one of five answers: the same; another hash (this one entry is bad, its author is
named, and nobody else is held up); not read yet (read on, then decide); gone with a restore; not known. That two people
were shown two histories is proven only by two signed heads, and the devices compare those when they meet.

**What the metadata group signs about a list**, with the time (2.5):
- **The head of the team log**: number, hash, restores, and the root of a hash tree over the rows as they are now
  (members, devices, groups). With one row and its path somebody outside can check that a member is still there (5.12).
  Every member plays the log through and compares, so a wrong root is a signed lie that the first member finds.
- **The head of a space**: number and hash of its member list, and for the files either the newest entry, or "never"
  with the number that the next entry gets.

**The log of a space** says how its files came to be what they are (libs/space-log). The head of a space has no
signature, so it only says where to look. It points to an entry, and the device that moved the head has made and signed
that entry (`azlin-space-entry-v2`, suite 3).
- An entry says its number, the hash (SHA-384) of the entry before it, the root of the files, the new packs with their
  lengths and sums, who made it, and the places in the space chain and in the team log at which the right to write is
  looked up. These places never fall along the log.
- **An entry says for each file what it did**, in a sealed list: new, changed from this version to that one, gone, or
  moved. Openly it says only how many files are gone, out of how many. A device computes the difference itself and
  compares. A difference that the list does not name is not taken, and the window says whose computer it was.
  - A file that lies on this disk with another content than the one named is kept, under a second name or as a new file.
    What is gone goes to the trash folder.
  - **Many deletions need a yes**: more than 10 files and more than half of the folder, or all of it, or more than 200
    within five minutes, each counted against yesterday too. The writing device asks before it makes the entry, and the
    yes is a passkey in it. Without it every other device keeps its files and asks once, and the first answer counts for
    all. Example: somebody unplugs the disk, and the folder looks empty.
  - A computer that was away longer than the log reaches back asks before it sends or deletes a file that it cannot
    place.
- **Names of files** have one table for whoever writes a name and whoever reads one (libs/beneath). A name such as `..`,
  one with `/`, or `.GIT` never gets into an entry. A bad name in somebody else's entry does not stop the entry: this
  one file is not put on the disk, and the list shows it with a way to rename it.
- A device takes a head only when the entry holds: the numbers and hashes fit, both signatures verify, and the author had
  the right to write there. Everything else is refused, and the window says why. When something cannot be read, the
  answer is "not known" and never "nothing new".
- To look a place up, every device and every node keeps, beside the team as it is now, at which place each member, device
  and group membership came and ended, and when each role in the space began. An author needs a role that reads and
  writes: an uploader makes no entry. A place that was not read yet is "not known" and never "had no right".
- A place in the log of the team that this device has not read is "not known" for a guest's entry too. Otherwise a guest
  could name a place of his own invention, and nobody after him could name a lower one.
- An entry is sealed with the key that the space had at the place that it names, not with an older or a newer one.
- A place says how much the author had read, and not what time it was. So a group membership with an end counts until one
  of the two logs has an entry from after that day. A new key of the space is one, and it is due on that day (5.6).
- **What a device signs while it waits (7.5) does not count.** The state under the signed head says until when it waits.
  Every device compares that with the signed time (2.5) and says "this device is in its waiting time until ...".
  Afterwards it asks again: the entry counts, except when somebody took the device out
  before the hold was over.
  - For that the leader's stamp of the removal counts, and not the time that its signer gave. Example: Bob says "that is
    not mine" on a phone without a network, and it arrives an hour after the end of the hold. Until then the node has
    taken what the device wrote, and others have gone on from it. If these entries were refused afterwards, nobody
    could read past them. So they stay, the managers see them in the list (5.6), and the new key ends the right.
- **A server cannot shorten a hold with an old stamp.** The hold is counted from the leader's stamp. Whoever signs an
  entry of the team log writes the time into it, and an entry whose time lies more than 10 minutes after its stamp is
  refused, by the metadata group and by every device that reads the log. An earlier time is fine: an entry that was
  signed without a network arrives later.
- Example: Bob left on Monday and still has the old key. On Tuesday he and a server put up a head without the file
  `contract.pdf`. Every device asks who signed the entry, and keeps the file.
- A device that was away reads the checkpoints. Each names all entries since the one before it. When the first one comes
  so late that its list has no room for the first entries of the space, a prune keeps those.
- After a restore the numbers go on above the highest one that the storage ever gave out, and at most 2^32 above the
  entry of the copy. A head or an entry that leaves out more is refused. Otherwise one false number near the highest one
  there is would be the last entry that the space ever gets.
- The first entry after a restore stands on the entry that the signed record names (2.17). One that stands on another is
  refused. Otherwise a member and a hacked server could leave out changes under cover of a true restore. A checkpoint
  whose list reaches back over the restore has to list that entry too, or begin at it.
- An entry names, by length and sum, a sealed list of the versions of files that it brought. A version is the SHA-384
  hash of its pointer (5.7).
- Compactions and checkpoints name a sealed table. It says for every version that the space keeps which entry brought
  it, so a new device need not read all the lists. The table consists of pages, and a new table names the old pages
  again when nothing in them has changed.
- **Who wrote a version** is said by the entry that brought it. The device opens that entry, checks it, and looks whether
  the version is in its list and whether the device named in the pointer has signed it. The table is only a hint where to
  look: a table that names an entry of somebody else is refused, with a sentence that says so.
- An entry and its list stay in the storage as long as one version that it brought is kept, over all compactions and
  checkpoints.

### 5.10 The account policy (set by `policy_set`; groups inherit and may only tighten)

The fields, with their defaults for personal, family, team and business accounts where the table gives them (full table:
tables.md, 5.10):
- **`credential_ttl_s`** (credential lifetime): 12 h for personal, family and team; 1 h for business.
- **`device_approval`**: self or quorum[^quorum] for all four kinds. *Example:* a mother has lost her only phone. The other
  owner of the family lets her new phone in. An account can set it to self.
- **`max_devices_per_member`**: 10.
- **`managed_default`**: no for personal; no for family (private spaces never); no for team; yes for business.
- **`sso_required`, `sso_max_age_s`** (single sign-on, SSO[^sso]): no for personal and family; optional for team and
  business. A max age keeps sessions through identity-service outages.
- **`escrow_open_wait_s`**[^key-escrow]: 72 h for an active member.
- **`audit_level`**: none for personal and family; admin for team; access summary for business (the values are none,
  admin, access_summary and access_full).
- **`admin_quorum`**: 1 for personal and family; business: 2 for admin changes, policy, escrow, escrow_open and quorum
  enrollments.
- **`link_policy`**: the audiences allowed, the maximum expiry, a password required for `anyone`, forced `preview_only`,
  forced watermark, `app_only` forced, whether uploads, edit, comments, open logs and slugs are allowed (5.12), and
  **`makers`**, who may make a link: readers for personal and family, editors for team and business, never a guest of
  another account. In a business a link is for people of the company until an admin opens it.
- **`request_policy`**: allowed, maximum expiry, maximum files and bytes.
- **`browser_devices`**: allowed for all four kinds. A business may forbid AzDrive in the browser (6.11).
- **`external_sharing`**: allowed for personal, family and team; same workspace only for business.
- **`allowed_networks`**: later: an allow-list checked in RAM, never stored.
- **`updates`**: auto / ... / `managed_by_mdm`.
- **`min_client`**: the smallest version of the program that may write, 0.0.0 until an admin sets one. It can never be
  above the version of the device that signs the rule.

There is no transport-inspection policy.

**Every rule has an end in both directions,** because a stricter one counts at once and must lock nobody out (full
table: tables.md, 5.10). Example: with the lifetime of a credential at one second nobody could work, so 15 minutes is
the smallest value. How long a new device waits is no rule of the account: the waits are fixed (7.5).
- **`admin_quorum`** counts as the smaller of two numbers: the rule, and how many admins there are besides the one it is
  about. Example: a company has two admins and the rule says 2. When one of them is taken over, the other one alone can
  take him out.
- **`sso_required`** does not apply to owners: when the company's sign-in is down, somebody has to be able to change the
  rule.

### 5.11 Access: entitlements, credentials, assertions, attestations

- **Entitlement v3** (`azlin-entitlement-v3`)[^entitlement] is signed[^digital-signature] by the payments key and
  submitted with `entitlement_put`. Its fields are `account`, `kind`, `seats`, `quota_bytes`, `retention_days`,
  `features` (team, sso, lock, audit, residency_choice, escrow, requests...), `period_until`, `state`, `regions_allowed`
  and `issued_at`. For an invitation it names the hash of a secret in place of the account, and counts once, for the
  first account that shows the secret. Consumer entitlements stay unlinkable to their payer. Business entitlements are
  linkable by design, because invoices name the company.
- **Credential v3** (`azlin-credential-v3`) is signed by the metadata group's credential key. Every signature of this
  section is a set of two, Ed25519[^ed25519] and ML-DSA-87[^ml-dsa] (suite 3, 5.5): a document with one of the two is
  refused. Its fields are:
  - **`account`, `member`, `device`**: who the credential is for.
  - **`holder`**: who may use it. For a device or an app it is the id (SHA-384) of the holder's public signing key.
    `hello` brings that key and a signature over the connection, so a copied credential is worth nothing without the
    private key. Only a credential for a link or a request says "whoever has it".
  - **`hardware`**: the device's key in a security chip (5.3), when the device has one. The credential is then
    refused without a signature of that key.
  - **`policy_epoch`**[^epoch]: a policy change invalidates older credentials.
  - **`scopes`**: scopes **only narrow**. They exist for links, requests, app principals[^principal] and continuous
    integration (CI). A device credential has none; nodes check grants in the registry.
  - **`issued_at`, `expires_at`, `key_epoch`, `nonce`**[^nonce]: as today.
  - **`place`**: how far the team log had come when the credential was given out (2.5).
  - **`sso`**: the identity provider[^idp] and the time of authentication.
- **Member assertion** (`azlin-member-assert-v2`, fetched with the `member_assert` verb) is signed by the metadata
  group. It carries the account, member, device, role, groups, the time of issue, an expiry (minutes), its **holder**
  and its place in the team log. The holder signs whom it is shown to: this connection, this room, or this service. So
  nobody can show somebody else's assertion as his own. **This is how
  services learn membership without storage access.** The device fetches one assertion and presents it to the service
  (meet org mode, the mail sending relay[^sending-relay], the identity service's admin API). A removed member gets no
  new assertion, so offboarding takes effect within the assertion lifetime. Services verify an assertion against the
  cluster's map anchors (static configuration) and the account id set at install.
  - **The groups are the effective groups of the member.** Membership goes up (7.2): a member of a group is in every
    group above it. The everyone group is listed for an active person who is no guest. A member that is not active is
    in no group. A membership that has an end counts up to that stamp.
  - **The list is sorted by group id and holds at most 128 ids.** When there are more, the groups the member is in
    directly stay, then the nearest groups above them. The claim of a verified assertion may carry 256 ids, so the
    issuer stays at half of it.
  - **A list of exactly 128 ids may be cut.** A service that needs a group that is not in such a list does not
    refuse. It asks the `member_get` verb (range 0x04) with the member and the group id. The answer brings the signed
    entries that let the member in, and the row under the signed head of the team log (5.9), so the service checks it
    itself. A shorter list is complete.
- **Single sign-on (SSO) attestation**[^sso] (`azlin-sso-attest-v1`) is signed by the account's identity service with
  the key that its `delegate` entry names. Fields: the account, member, device, subject hash, authentication time and
  expiry. With `sso_required`, a refresh needs an attestation younger than `sso_max_age_s`.
- **Addresses of devices**: for a direct connection a device signs where it can be reached, for at most one hour ahead.
- **Invites**: a `member_invite` entry carries the hash of a secret. The link `https://azlin.io/i/<id>#<secret>`
  travels on any channel. There is no separate invite table.
  - A mailed invite is a bearer secret[^bearer-secret] that anyone who reads the mailbox could use first. So the
    joiner's device shows its fingerprint phrase, and the inviter's device confirms it (in person, by phone or in a
    call), as device linking does (7.4), before the `member_join` entry takes effect.

### 5.12 Sharing: links, requests, external members

**Links** (`reg_link`). Every link option is part of v1. Each option has one of three strengths, and the apps show the
strength next to the option:
- **key**: enforced by cryptography. The protection holds even if our servers are broken into.
- **server**: the nodes refuse to serve the ciphertext. The protection holds for anyone who has not downloaded the
  ciphertext already.
- **app**: the Azlin apps (desktop, phone, `drive.azlin.io`) obey the option, and a modified app would not. The label
  says so, for example "Preview only (our apps won't save it)".

The link options, by group; each option names its values and its strength (full table: tables.md, 5.12):
- **who**:
  - `audience`: `anyone` with the link; `signed_in` (any Azlin account); `members` (this account, or chosen groups);
    `people` (named people: the share key is wrapped[^key-wrap] to each one's member key, so a forwarded URL opens
    nothing); `approval` (anyone may ask, and a device of the sharer approves). Strength: key for `anyone`, `people`
    and `approval`; server for `signed_in` and `members`.
  - `password`: with any audience; checked with OPAQUE[^opaque] (below). Strength: key and server.
  - `app_only`: the link does not open in `drive.azlin.io`. Strength: app.
- **what**:
  - `kind`: `file`, `selection` (hand-picked files), `folder_snapshot`, `folder_live` (follows edits) or `version` (one
    pinned version). Strength: key (the manifest holds keys only for what is shared, and no other file's name).
  - `subfolders`: with or without. Strength: key.
- **when**:
  - `not_before` and `expires_at`: dates. Strength: server.
  - `expires_after_open`: a duration from the first open. Strength: server.
  - `idle_expiry`: days without an open. Strength: server.
  - `one_time`: the first complete download revokes it. Strength: server.
- **how much**:
  - `max_downloads` and `bytes_cap`: counts, bytes. Strength: server.
  - `max_devices`: distinct devices or browsers, counted by a random token each keeps (never an address). Strength:
    server.
- **rights**:
  - `download` or `preview_only`: with preview only, no save, export, print or copy; screenshots are blocked where the
    platform allows (Android). Strength: app.
  - `allow_upload`: recipients add files through a paired request (Requests, below); the space's devices adopt them into
    the shared folder. Strength: key and server.
  - `edit`: named audiences only: the recipient becomes an external member with write access (a `reg_grant`) once a
    device of the sharer confirms. Strength: key and server.
  - `comment`: signed-in audiences: recipients append to the link's comment log (an append log, 5.13). Strength: server.
  - `allow_reshare`: whether the apps offer to share it on. Strength: app.
  - `watermark`: previews carry the viewer's account name, or "link `<id>` · date" for an anonymous viewer. Strength:
    app.
- **telling the sharer**:
  - `notify`: never, the first open, every open; delivered as `link_used` (5.13). Strength: server.
  - `open_log`: signed-in audiences only, off by default: which account or member opened it and when; the recipient is
    told before opening (M7). Strength: server.
- **presentation**:
  - `title` and `message`: sealed[^sealed-object] under the link key, so only recipients read them. Strength: key.
  - `slug`: a readable name instead of the random id; only with a password or a named audience, because a name can be
    guessed. Strength: server.

`reg_link` holds `link_id`, `slug`, `space_id`, `created_by`, `kind`, `manifest_object` (the AZS2 manifest), `grants`
(the objects and byte ranges it may read; nothing else in a pack is served), `follow_latest`, the options above,
`opaque_record`, `wraps` (for `people` and `approval`), `request_id` (the paired request), `comment_log`, the counters
(`downloads`, `bytes_served`, `devices_seen` as hashed tokens, `first_open_at`), `paused`, `revoked_at` and
`created_at`.

**How the parts work**:
- **The URL** is `https://drive.azlin.io/l/<link id or slug>#<share key>`. The link id has ~60 random bits. The key is
  in the URL fragment[^url-fragment], which never reaches a server. **AZS2** is AZS1 plus the chunk tables with chunk
  keys, so the share key opens exactly the shared files. Every link carries its own key, separate from any account key,
  and Azlin never holds it. For copying a link again on another device, `reg_link` keeps this key sealed with the key of
  the space, and gives it only to those who may change the link. When a manager is taken out, the app asks whether the
  links get new addresses.
  - **A link from another cluster** (self-hosted, a region) also carries a cluster hint in the fragment after the key:
    the cluster's anchor hash and one connection string (2.3), so the recipient's app finds the cluster. Such links
    open in the apps or in that cluster's own browser front end (8.7). The bridge of `drive.azlin.io` serves only
    Azlin's clusters.
- **"Copy link"** copies the long link with the key after `#`. **"Copy link without key"** leaves the key out, so that
  the sender can pass the key on another way. Azlin runs no short links; a workspace may run its own on its domain
  (8.7).
- **Nobody at Azlin can peek.** `reg_link` holds no key, no file name and no title in clear (titles and messages are
  sealed under the link key). AzCtl shows link ids and counters only and has no "open" action. The operator sees content
  only when a reporter attaches the full link (3.9).
- **Video and audio play while they download.** The player asks for the next range, the app fetches those chunks,
  decrypts them on the device and hands them to the player (the native players on desktop and phone, Media Source
  Extensions[^media-source-extensions] in the browser). Seeking fetches the range it needs. The smaller renditions in a
  file's pointer (`streams`, 5.7) serve slow lines.
- **"Only this person can open it"** is an option in the share dialog. The link's key reaches only the recipient, so the
  URL alone opens nothing. AzDrive takes the strongest way the recipient supports, found by the same lookup as mail
  (6.3), and asks in the same short box when it is unclear:
  1. For an Azlin user, the share key is wrapped to their member key (the `people` audience).
  2. For someone whose mail program decrypts OpenPGP[^openpgp] or S/MIME[^s-mime], AzDrive sends the link, key
     included, inside an encrypted mail through the sender's mail. Nobody loads a key into a browser.
  3. For anyone else, the sender passes a password on another way (a phone call, a text message), and the password is
     checked with OPAQUE (below). AzDrive suggests a readable password and offers "Copy password" apart from
     "Copy link", with a reminder to use different channels.

  Nobody but the recipient can see such content, so Azlin cannot review a report about it; a recipient who reports
  attaches the content themselves.
- **Resolving**: `link_resolve` checks every server option (dates, counts, devices, `paused`, blocks, the audience),
  counts the open, and returns the manifest object and a **link credential**. The link credential is:
  - short-lived (15 minutes, renewed while the link allows it) and limited to the link's grants;
  - also valid for `request_upload` to the paired request and `log_append` to the comment log, where those are on;
  - used for everything after resolving, including tier 2 of the gate through a relay (3.7).
- **Passwords with OPAQUE** (an asymmetric password protocol; the `opaque-ke` crate[^crate]):
  - The creating device registers the password. The metadata group keeps only the OPAQUE record, under the account's
    own OPAQUE server setup (`opaque_setup`, 5.3).
  - The export key depends on that setup, so it moves with the account (2.4) and is in every snapshot[^snapshot]: a
    password link still opens after an account move or a rebuilt group. A test moves an account and then opens its
    password link.
  - Opening a link runs `link_login` (two messages). A successful login gives the recipient OPAQUE's export key. The
    link's real key is derived from the URL's key and that export key, so both the URL and the password are needed.
  - Each guess costs a round trip, counted at the first message, which every attempt must send. The limit is
    five guesses per link per hour (est.); then the link sleeps for an hour and the sharer is told. Nobody can guess
    offline without first breaking into the metadata group.
- **Asking for access** (`approval`):
  1. The recipient's app sends a sealed request with its member key through the link's paired request.
  2. The request arrives as a notice on the sharer's devices (7.10).
  3. Approving wraps the share key to that member key (`link_update`), and the recipient's app opens the link.
- **Live folders** (`folder_live`): writers re-point the link at each new version and add the new chunk keys to its
  manifest.
- **Changing a link**:
  - Server options change at any time (`link_update`).
  - Who can decrypt changes only by **rotating**[^key-rotation] the link: it gets a new id and key, and the old URL
    stops at once.
  - `paused` stops and resumes a link without changing it, and `link_revoke` ends it.
  - AzDrive's "My links" lists every link across spaces with its options and counters, with pause and revoke for many
    at once.
- **Admin bounds**: `link_policy` (5.10) decides which options members may use and forces some; groups only tighten.
  A workspace can switch public links off for its members.
- **Opening**:
  - In the Azlin apps, which register `drive.azlin.io/l/`, `azlin.io/r/` and `azlin.io/i/` as app links (universal
    links[^universal-links], Android app links, a desktop URL handler).
  - Without the app, in `drive.azlin.io` (6.11), unless the link is `app_only`.
  - `drive.azlin.io` is a host of its own under `azlin.io`, so a filter that flags one host leaves `azlin.io`, its
    invites and its file requests working. Lists that block a whole registrable domain[^registrable-domain] would catch
    both; that risk is accepted, and reports, paused links and the per-account switch (3.9) keep abuse short. AzCtl's
    daily report shows whether any host is on a public blocklist.
- **Scanners and previews**: an open counts only after the human step (the "Open" or "Download" button in the app or in
  `drive.azlin.io`), and `one_time` is used up when the first complete download ends, not at `link_resolve`. So mail
  gateways that pre-open links and chat previews consume and count nothing. They cannot fetch content anyway, because
  the key is in the fragment.
- **Bots guessing link ids**: misses at `link_resolve` are budgeted per credential and, at the bridge, per client
  address in random-access memory (RAM) only (R2). A client with many misses gets Retry[^quic-retry] and slows down.
- **Links used as a content delivery network (CDN)**[^cdn]: a public link's downloads count against the sharer's
  monthly download budget (3.8), and each public link has a daily download cap set per plan. Hotlinking[^hotlinking]
  needs the WebAssembly (wasm)[^webassembly] app and the key, so it does not work.
- **Reports** (3.9): a link reported from three different devices (est.) pauses until the operator decides. An account
  reported from five devices within 30 days (est.) loses public links (`links_disabled`, 5.3). No content is looked at.
- Links are counted, never logged, except the `open_log` option (M7). `link_blocks` in `ctl` (signed, 4.1) stay for
  takedowns.

**Requests** (`reg_request`). A file request is an order of the space's member list (`request_set`, `request_end`),
signed by a manager. A device takes a file in only when the request stands there and has not ended.
- Columns: `request_id`, `space_id`, `recipient_pub`, `recipient_pq`, `writer_pub` (optional: the only key whose signed
  drops it accepts, e.g. a mail ingress[^mail-ingress]; the device checks it again), `expires_at`, `max_files` and
  `max_bytes` (both always set, 100 files and 1 GB unless a manager says otherwise), the received counts,
  `revoked_at`.
- Requests are bearer[^bearer-secret], non-rotating and upload-only. The holder writes **AZD2** drops (a generalized
  form of AZD1, the mail drops) to `.azlin/drop/<request>/`. The holder can encrypt to the space's request key but never
  read anything.
- The space's devices adopt the drops. The owner's quota pays.
- Uses:
  - file requests: `https://azlin.io/r/<id>#<request public key>`, opened in the app;
  - mail ingress, one request per mailbox, listed in the ingress's routing table;
  - notices dropped into a member's inbox space (7.10);
  - a link's uploads and access requests (`allow_upload`, `approval`): the link's paired request;
  - the uploader of a space: his grant names his request.

**Wrong passwords at a link** are counted for each client first (5 an hour) and for the link as a whole with a higher
number (200 an hour), so a stranger cannot shut the customer out.

**External members**: an external member is a `reg_grant` row with a member of another account. The share caps and
payer rule apply. "Share by handle" waits for a directory service (open question). Until then, contact keys travel out
of band (through another channel; exists: `azlin-contact:`).
- **How the two sides check each other.** Neither side reads the other one's team log. `member_get` brings two proofs:
  1. **He came**: the signed entries that brought the member and his device, and those that gave their signers the
     right, back to the first entry of that account. The invitation and the grant name its hash.
  2. **He is still there**: his row and its path to the root in the signed head of that team log (5.9). "Not there" is
     proven by the two neighbours in the order. A row that is not shown is "not known".

  When others have written into the log while an order still had to be signed, the device of one of its signers puts it
  into an entry of its own (`order_carry`). The proof then has the signature of that device under the entry, and under
  the order those of whoever gave it and of whoever put it in. Example: Anna has signed that Carol becomes an
  administrator, and then she gives it up. Whoever has kept the text cannot put it in without her device or that of a
  second administrator who signed it. An order counts once, and for a day. Whether something about its signers had
  changed in between is asked by the servers and by everybody who reads the whole log.

  The other side learns keys and numbers of the people who write in the space, and no names and no list. An invitation
  also names the groups in it, by their numbers. That he was let in by the right people is proven. That he is still
  there today is the word of the metadata group, at most 10 minutes old. The grant also names how far the guest's own
  team log had come, and a new key names that place for each account of a guest.
- **What a row says** (libs/teamlog, `rows`; checked by libs/guest-proof). The rows stand in the order of a hash over
  their kind and number. The two neighbours of a missing row come closed, as two hashes each, so whoever asks for a
  stranger does not learn the numbers of two other people.
  - A row names the place of the team log from which somebody has his role, and the place from which he is out. So what
    Bob wrote until he left still counts on a phone that Carol buys a year later.
  - It also names the time from which he is out, and every time in which he was suspended, each with its two places and
    its two times. What his devices signed in such a time counts for nobody, also after he has come back.
  - It names the entry that brought his newest key, the id of that key, and whether the key is still good or a new one
    is due.
  - That somebody belongs to his account now is known only under the newest signed head that the device has seen. Under
    an older head a row only proves that he was out.
  - The rows of the people who let him in come along, so an administrator who has left brings nobody in with his old
    key.
  - Rows show that somebody is in a group. That he is in no further group they cannot show, so where it matters the
    answer stays "not known", and the entry waits. Example: Anna writes in her own name, and the group "leads" manages
    the conversation. What she writes counts at once. When she makes somebody an administrator of the conversation, a
    guest's device first asks whether she was in "leads".
- **To which key a guest gets something sealed.** Example: Bob is taken out of "Plans", and Anna's laptop makes the next
  key. Carol of another company is in there as well. The answer about Carol brings the entry that named her newest key
  (`genesis`, `member_join` or `member_rekey`), signed by a device of her own, with the entries that let this device in.
  The public key is taken only from that entry, and its id has to be the one in the row. The metadata group signs the
  row, so with the id alone whoever has the servers could name a key of his own.
  - While her key is due she gets no key of a space. She gets it when a device of hers has made the next one.
  - A row that names an older key than the one that the device knows, or that calls a key good again that was due, is
    refused.
  - It is an answer of now: the head of her row is at most 10 minutes old, and nothing signed has named a later place.
  - A device that knows itself that one of her devices was taken out after that key seals nothing to it, whatever the
    row says.
- **Who takes care of a space.** A guest can manage a space, and he is never counted as the one who takes care of it:
  his own company can let him go at any time. When nobody of the own account manages a space, an administrator may name
  a manager, and the list of the spaces without a manager (`space_list`) shows it.
- **About whom one may ask.** A member may ask about everybody in his own account. Over a space one may ask about the
  people whose signature can stand in it: who has a right there or had one, himself or through a group, and those who
  are or were owner or administrator of the space's account. About a group one may ask only when it has or had a right
  in the space. For everybody else the answer is the same as for a number that nobody has.
- **When a guest is out.** Each question of a guest is decided by both logs as they stand at that moment: the member list
  of the space, and the team log of his own account. So a guest who was taken out of either is refused at his next
  question, also on a connection that has been open since the morning. When he comes back with his old key, or with a
  grant that names an old place of his account's log, his account's newest entry decides, and he stays out.
- **What the word of the metadata group covers.** The entries prove who let somebody in and which role he was given. The
  signed head says what holds now: who is still there, who is in which group, and until when a device waits. Every
  member computes the same root from the entries, so a wrong one is found inside the account (5.9). How many signatures
  an order needed is checked by the metadata group and by the members, who know the policy of that time; an outsider
  sees that an entry was signed by somebody whose role allows it.
  - A device never takes a head with a lower place than one that something signed has named: an entry of the space, the
    grant, the table of a new key.
  - A head gets a time that is not before the newest entry under it, also when the clock of the server that signs it is
    a little behind.
  - A head signed by a key that the device does not know is no lie. It asks for the newest signed map first (2.11),
    and takes nothing until the key stands there.
  - So a hacked group can hold back the newest removal, or the newest key, from the other side until something signed
    names a later place. The next key of the space does that for each account of a guest. It can never add somebody.
  - How a guest reads the member list: each entry is checked with proofs about whoever signed it, at the place that the
    entry names. That a guest was let in with the right to do so is checked the same way. Whether an order had enough
    signatures, and whether a passkey said yes, he takes from the group.
  - The other way round a member's device sees that a guest signed with a device of his account and that he is still
    there. How his company let that device in, by which policy and after which wait, it takes from the group.
- **Limits of `member_get`.** An answer holds the way back over about nine administrators who let in one another in a
  row. A longer one gets no answer and is never shortened. The two accounts have to be kept by the same metadata
  group; a grant for an account of another group is refused as "not known".
- **What stays open for guests**: a guest writes with the devices of his own account, and only that account's team log
  says which devices it has. When the guest's account removes a device, entries that this device signs under an older
  place of that team log still count in the space. That ends when another entry of the same account names a newer place,
  or when the owner of the space ends the guest's grant.
  - A device notes each newer place together with the entry that named it. After a restore the places up to the newest
    entry that both have stay, and later ones are forgotten. Example: entry 88 names place 25, entry 91 names place 26,
    and the storage is set back to entry 90. A removed device that names place 10 is still refused. An honest one that
    names 25 is taken, because nobody else knows of the 26.

### 5.13 Sync: events, watch, push, append logs, peers

**Events.** Each event has a name and a payload:
- **`head_changed`** carries the space and its version.
- **`log_appended`** carries, for the team log, the op and the subject; for a space chain, the space.
- **`revoked`** carries a device or a member.
- **`key_epoch`** carries the space or group and the epoch[^epoch]. Only whoever may read in the space, or is in the
  group, hears it: a guest does not learn which groups an account has.
- **`policy_changed`** carries the policy epoch.
- **`inbox_item`** carries the request and a count.
- **`objects_written`** carries the object keys before the commit (other devices prefetch them).
- **`peer_online`** carries the device and its iroh id[^iroh], for sync over the local network (LAN sync).
- **`link_used`** carries the link and its downloads.
- **`key_arrived`** carries the account or the space in which a sealed key has come: for the member, or for a group in
  which he is. It names neither the key nor who brought it. The device asks for its keys there, and checks them as always.
- **`key_awaited`** carries the account or the space in which somebody has a sealed key that does not open. It does not
  name him. Only a device that may bring another key hears it: for a wrap to one person, whoever has the key; for a wrap
  that a whole group opens, whoever could give the group or the space a new key. It waits a random time of at most ten
  minutes, asks who misses a key, and seals it again.
  - Example: Bob's phone says that its wrap for the space "Offer" does not open. Anna's laptop hears `key_awaited` for
    "Offer", asks, and seals the key to Bob again. Bob's phone hears `key_arrived`. Carol is a guest there and cannot
    bring a key, so her laptop hears neither of the two.
  - Both are hints. A device that misses one finds the key with its regular, slow question.

**Where events come from.** Every event is derived from a committed Raft[^raft] entry by a pure function[^pure-function]
of that entry (1.4 rule 3). So every replica derives the same events with the same index, the entry's Raft log index,
and a duplicate is recognized by its index.

**The event feed, node to node**:
- Each node receives compact event records from a voter over `wg0`[^wireguard], in the control class (3.6). A record
  holds the space or account, the kind, the version and the index, about 40 bytes (est.).
- Every voter applies the same log, so any voter can serve the feed. A node takes the feed from its nearest voter. When
  the feed stalls (no record and no heartbeat[^heartbeat] for 2 s), the node switches to another voter and resumes from
  its last index.
- Each node keeps about the last 10 minutes (est.) of events in a bounded ring[^ring-buffer] (1.4 rule 4).

**`watch`, device to node**:
- **One stream per device, to its home node**, never to the leader.
  - The home node is the first node in the rendezvous-hash[^rendezvous-hashing] order of the device id over the healthy
    storage nodes of the account's region. The second node in that order is the backup.
  - Every node and device computes the same order, so no table records where a device is.
- **Sticky**: a device leaves its home only when the home is out or answers `overloaded`. It returns after the home has
  been healthy for 5 minutes.
- **The device says what it wants**, per space, and updates it as its screens change. What no screen shows is not sent
  (the rule AzMeet applies to video, 6.4). The levels are:
  - **`live`**: the space is open on screen (a folder in view, an open chat). Every change is delivered at once.
  - **`sync`**: the space is synced on this device. At most one event per space per 5 s (est.) is delivered.
  - **`notify`**: the member belongs to the space, but the space is not synced on this device (a muted chat, a team
    space not on this device). Only notices are delivered: `inbox_item`, and `log_appended` entries addressed to the
    member.
  - **none**: everything else. Nothing is delivered.
- **Security events** (`revoked`, `policy_changed`, and `key_epoch` of his spaces and groups) reach every device of the
  member, whatever it asked for.
- **The home node checks each subscribed space against the registry**, so events never tell a device more than
  `head_get` would.
- **Resume from a cursor.** A device's spaces can live in several metadata groups, and an account move changes the
  index space, so the cursor is a set of (group, group epoch, index), one per group. An account move or a restore
  raises the group epoch (2.4, 2.17). A device that reconnects sends its cursor, and the node replays from its ring. A
  cursor from an older epoch, one older than the ring, or one ahead of the ring gets `resync`. The device and the node
  then compare their lists instead of the device fetching every head, using range-based set
  reconciliation[^range-based-set-reconciliation]:
  1. The device sends fingerprints (the XOR (exclusive or) of `BLAKE3(exporter ‖ space ‖ version)`[^blake3]) over
     ranges of its sorted space list. The exporter is the 64 bytes that only the two ends of this connection know, the
     same that `hello` signs. Without it somebody who shares some hundred spaces with a person could choose their
     versions so that a change in another space does not show.
  2. The node answers which ranges differ.
  3. They split those ranges until single spaces remain.

  The cost grows with the number of changed spaces, not with the number of spaces.
- **Bounded, newest first.** For each device the node keeps at most one pending event per (space, kind), the newest. A
  newer `head_changed` replaces an older one, because the device reads the head anyway. So a slow device's queue is
  bounded by its subscriptions, not by the number of changes. Under pressure the node sends events in this order:
  1. security events, never coalesced away;
  2. notices, and `key_arrived`;
  3. `head_changed`;
  4. `key_awaited`, `objects_written`, `peer_online` and `link_used`, which are dropped first.
- **`key_awaited` once an hour.** A node says it for the same account or space at most once an hour: the first time at
  once, and what comes in between together, when the hour is over. Otherwise one person who calls all keys that are
  sealed to him damaged, each three times a day, makes every device of a space ask some ninety times a day. No wait is
  lost by it: the event names no person and no key, and the list that the device then reads has everybody in it.
- **Network changes**: the stream runs on noq's multipath QUIC[^noq][^quic], so a move from Wi-Fi to cable or mobile
  data migrates the connection instead of reconnecting. A keep-alive packet every 25 s (est.) holds the network address
  translation (NAT)[^nat] mappings open.
- **Cost on the node**: an idle QUIC connection holds tens of KB (est.; measured in 12, kept small as 2.5 describes).
  100,000 devices over six nodes are about 17,000 each. The cap is in 2.5; at the cap a node answers `overloaded` and
  the device goes to its backup. At 1,000,000 devices the same six nodes would hold about 170,000 each, above the cap:
  then more nodes or smaller connections, whichever the measurement favours.

**Push[^push-notification], for devices that cannot hold a stream**:
- Phones suspend apps in the background, so an app cannot keep `watch` open. The only way to wake it is Apple's push
  service (Apple Push Notification service, APNs[^apns]) or Google's (Firebase Cloud Messaging, FCM[^fcm]), and only the
  app's publisher may send to them, with its own certificate.
- Hence **the push relay**: a small stateless Azlin service holding that certificate. Self-hosted clusters use it too,
  because the apps' certificates are Azlin's.
- **The home node decides.** When an event arrives for a device that has no open stream, its home node (or the backup
  while the home is out) sends the device's `push_sealed` token[^push-token] and the push kind to the relay over
  `azlin/1` (User Datagram Protocol, UDP[^udp]). Only the relay can open the token. The relay calls APNs or FCM over
  HTTPS with a content-free payload.
- **Two kinds**:
  - **`alert`**:
    - For: a message or mail to the member, a mention, an invitation, a security notice.
    - APNs / FCM: a visible notification marked mutable[^mutable-notification] (APNs) or high priority (FCM), saying
      only "New activity".
    - The app: a notification extension wakes, fetches the item over `azlin/1`, decrypts it on the device and shows the
      real text (as AzCtl's alerts, 4.1).
  - **`background`**:
    - For: a synced space changed.
    - APNs / FCM: a background push (APNs) or normal priority (FCM).
    - The app: syncs when the system grants it time.
- **The platforms' limits**:
  - Apple delivers background pushes at its discretion and asks for at most two or three an hour. Google
    deprioritizes high-priority messages that show no notification.
  - So `background` is coalesced to at most one per device per 20 minutes (est.), and `alert` is sent only when the
    app will show something.
  - On a phone, files sync when the app opens or when the system grants time; messages and mail notify at once.
- A duplicate push (home and backup both sending during a failover) is harmless: the app ignores an index it has
  already handled.

**Append logs, transfers between devices, heads**:
- **Append logs** (`log_append`, `log_get`) are server-sequenced small sealed[^sealed-object] records kept in the
  metadata group and compacted by clients into packs. They serve chat, audit segments, mail state markers and the orders
  of a space (5.8). Uncompacted bytes count against the account's quota and are capped per account (2.5), because the
  voters' solid-state drive (SSD) must not fill when no device compacts.
  - **A record is signed** and says who wrote it (a device with its places in the two lists, the metadata group, or a
    visitor over a link), the key it is sealed with, and `before`: the last record that its author had read.
  - **The running hash.** Each place of a log has a hash over the hash of the place before and the text of its record.
    `before` names it, so one value stands for everything before, in its order. A record that is left out, repeated,
    swapped or put in is noticed by everybody who reads a later one.
  - **What counts**: a record up to the end that a new key names (5.6) counts by its author's right at the place that it
    names. After that end, a record with the old key counts only when its author still had the right at the new key. One
    that does not count is folded away with a line that says so, never dropped without a word.
  - **Tidying up is a signed record too.** It names the pack by its whole hash, the first and the last record, and how
    many they are. The node runs the hash over the records in the pack before it hides the old ones.
  - **The same text twice counts once**, at its first place. Two messages with the same words differ, because each names
    what stood before it.
  - **The number of a record** is the number of the newest restore of the whole storage times 2^32, plus the place in the
    log. The newest one when the record is written counts, also for a space that is younger than the restore. The places
    have no gap, also over a restore. Example: the log has 100 records in the copy, and the restore of
    Friday is F, so the next record is F·2^32 + 101. The same copy brought back on Saturday goes on with S·2^32 + 101, so
    two records never have one number. A reader asks for the signed record of the restore that a number names. It says
    how far he goes back and what was lost. Every other gap is an alarm.
  - **An order is never refused for lack of room** (5.8), and neither is tidying up. The limit counts messages.
  - **What stays open**: a server can hold back the newest message, because nobody has named it yet. So a message shows
    "arrived" only when a signed record of another device stands on it.
- **Transfers between devices use iroh-blobs**: LAN sync's pack fetches, and the compute mesh's files and artefacts.
  - A pack is a blob named by the BLAKE3 hash of its ciphertext, which the chunk index records (5.7).
  - iroh-blobs checks the bytes against that hash while they stream. BLAKE3 is a tree, so each small piece is verified
    on its own, and a bad peer is caught after a few KiB, not after 4 MiB.
  - A broken transfer resumes from its last verified range, and a device can fetch ranges of one pack from several
    peers at once.
  - The AEAD (authenticated encryption with associated data)[^aead] still authenticates every object by its associated
    data (5.7), as for packs from storage.
  - A device serves a pack only to a device of a member of that space: the requester presents its member assertion
    (5.11), and the serving device checks it against the space's chain.
  - Peers are found through `peer_online` and the iroh ids devices publish (`p2p_id`, 5.3).
- **A head never goes backwards.** A device refuses a space head older than the newest it has seen. The only way back
  is an announced restore (`restore_as_of` for one space, the off-site copy for a server). The metadata group writes the
  record of it and the operator signs it with the map key; devices heal from that announcement only. A restore from the
  off-site copy re-anchors every position at once through its restore record (2.17), and the head of a space may then
  point only to the entry that the record names. The restore of one space has one row, the log of that space. Member
  lists and team logs do not go back with it, so a device goes on with them as before. An owner who sets one space back
  to yesterday needs none of this: he writes an ordinary new entry with yesterday's files.
- **A device that was ahead of the copy** does not ask whether its last entry still counts: the signed lists were set
  back too, and at the place that the entry names stands nothing, or later something else. It goes on from the newest
  entry that both have, and offers again what the storage has lost.
  - That holds only when the history of the storage goes on from the entry that the record names. Any other history is
    refused as before, although there was a restore.
  - The number of an entry does not say whether both have it. So a device notes the hashes of its own history: the last
    256 entries, and before them single ones, each at most twice as far back as the one after it. The common entry is
    the newest one of the storage whose hash is in the note.
  - When the true common entry is not in the note, or was deleted, an older one is found. Then the program offers no
    deletion: a file that is gone here and still in the storage comes back. Otherwise it could delete a file that
    somebody has added again after the restore. It offers deletions only when the common entry is the last one of the
    copy.
  - The common entry can lie before the one that the record names. Restore 1 goes back to entry 90, the device writes
    on, and restore 2 brings a better copy with 95 entries. The device never had 91 to 95. If it went on from 95, it
    would take their files for deleted here. With each restore the note forgets what the storage has lost.
  - A device that is new in a space, or has lost its note, reads back to the newest checkpoint once and notes the
    entries on the way and those that the checkpoint lists.
- **A false entry is no reason for the loss of good ones.** An entry of somebody who was removed falls with the new key
  (5.6), and the device goes on from the newest entry that both have. When good entries of the device came after that
  one and the storage does not have them, it goes on from nowhere and tells the person that the storage shows another
  history. Example: a computer has Anna's entries 101 and 102, and a hacked server gives it a false 103 on top. Then
  the server shows entry 100 again. The 103 falls, and the computer says that 101 and 102 are missing.
  - The false entry names the one before it, and the list of a checkpoint names many. That is the word of its author.
    So the entry that both have is one that the device has read itself, when there is one of its own in between that the
    storage does not have. Example: the server has shown another computer another 101 and a 102 on top. Bob lists "101,
    102" with the first 101 and the second 102. Then the storage shows that 102. Both have entry 100.
  - Each entry of the device falls for a reason of its own. A new key that names entry 101 makes another 101 false, and
    not a 102 that stands on the named one.
  - A false entry can name one that was never stored, or rubbish. What only a false entry names is checked like a
    stranger's entry, with its signature, and is passed over when nobody can judge it. Otherwise one member who leaves
    could stop every device that took an entry of his. The search waits only where the same question can have another
    answer in a moment: the storage gives no answer, a key that the member list names is not there yet, a new device
    is in its waiting time.
  - A server can hide a good entry in the same way. So the device names what it has passed over, with the reason, and
    the person hears of it. Until then the program takes no file away, neither on the device nor in the storage. Only
    when the bytes have the right hash and are no entry of this space, nothing is missing.
  - The common entry can then be older than the newest one that both had. So a deletion of the device is only what is
    gone since the entry that fell, and not what is gone since the common one.
- **A device that was shown another history before the restore**: a hacked server has shown one computer false entries
  91 to 97, and the operator sets the storage back to the true entry 95. The computer had an entry 95 too, another one.
  Its note says so: one of its hashes up to the end of the copy is not in the storage's history, or the end of the copy
  is not in the note. What the operator has signed is the true history, also when the false one is the shorter one. The
  device goes on from the last entry that both have, tells the person, and offers no deletion, because a false entry can
  have taken those files away.
- **What a device cannot notice**: a device that remembers nothing, on its first day for example, takes an older entry
  with its own old number, because the entry is real and only a newer one would prove that it is old. It knows of a newer
  one as far as the signed head of the space's chain says so, which is at most ten minutes old (5.9). A device that has
  taken an entry before refuses every older one.
- **What waits for the new key**: somebody who was removed and a hacked server can add changes to a space together until
  it has its new key (5.6). They carry his name, the older versions stay, and the managers get the list of them.

### 5.14 Audit

- **The signed team log is the admin audit.**
- **Access audit**: with `audit_level` above `none`, the metadata group appends per-account events through `log_append`
  to the `system_audit` space. Each event holds the time, member, device, op, space, object and bytes, and never an IP
  address. The events are sealed[^sealed-object] to `audit_pub`. Nodes do not write objects into customer
  buckets[^bucket].
- Admins resolve object keys to file names on their own devices, so a zero-knowledge[^zero-knowledge] server still gives
  a full access audit.
- Nothing per member goes to `tele`.

### 5.15 Metadata and IP privacy

**Adversaries**: a curious or compromised operator or node, the hosting provider, a network observer and authority
requests. **Goal**: servers see as little as the protocol allows, keep what they must see in random-access memory (RAM),
and can hand over nothing they never stored.

**Who sees what, and the target**:
- **A client's Internet Protocol (IP) address while connected**: seen by nodes and company relays. Target: never stored
  (R1-R3).
- **The link between a payer and an account**: seen by payments. Target: blind tokens[^blind-signature]. The payer's IP
  address reaches `pay.azlin.io` during checkout and is never stored (R1). A later option is Oblivious HTTP
  (OHTTP)[^ohttp] for the checkout requests.
- **The link between an account and an IP address**: seen by nodes. Target: never stored; a virtual private network
  (VPN)[^vpn] and MASQUE[^masque] for those who want it hidden (M2).
- **Two accounts on one device**: seen by nodes. Target: separate connections, keys and tickets[^resumption-ticket] per
  account (M3).
- **File sizes, counts, timing**: seen by nodes. Target: packs padded[^padding] to buckets (M4), commits
  debounced[^debounce] (M5).
- **Who shares with whom**: seen by the registry. Target: pseudonymous ids[^pseudonymous-id]; capability
  grants[^capability] where an account wants to hide even that (M6).
- **Who opens a link**: seen by link serving. Target: counters only; the open log is the one exception (M7).
- **When a device is notified**: seen by APNs[^apns] and FCM[^fcm]. Target: content-free payloads, tokens[^push-token]
  sealed[^sealed-object] to the relay (M9).
- **Which spaces a device has open on screen**: seen by its home node. Target: the `watch` level `live` says so, updated
  as screens change (5.13); RAM only.
- **The others' IP addresses in a direct call**: seen by every participant. Target: stated in the product; AzMeet says
  so before a public call with strangers (6.4).

**Rules** (enforced by tests):
- **R1**: no client IP address, prefix or unkeyed hash of one is written to disk, a database, a log that leaves RAM,
  telemetry[^telemetry] or an audit record, in any layer, services included. Where a shared limit is needed:
  `HMAC(daily key, address)`, a keyed-hash message authentication code (HMAC)[^hmac], with the key in memory only. This
  covers the payments service's and the meet service's rate limits, which live in memory.
- **R2**: in memory an address serves only connection state, eXpress Data Path (XDP)[^xdp] and nftables[^nftables]
  budgets (least-recently-used (LRU)[^lru] maps with TTLs[^ttl] (time-to-live values) of seconds to minutes) and rate
  limits. None is exported; `tele` counters are per node.
- **R3**: a schema gate fails the build if any column of any database or of `meta.db` holds a customer address, or an
  exact time where a day start is required. The allow-list is the operator's own: `cluster_addr`, Intelligent Platform
  Management Interface (IPMI)[^ipmi] addresses in `ops`.
- **R4**: no third-party analytics or crash reporting from the apps. Crash reports, if any, go to our endpoint through
  OHTTP.

**Mechanisms**:
- **M1 Oblivious HTTP** (Request for Comments, RFC 9458), later and optional, is for the checkout requests to
  `pay.azlin.io`, so even a compromised payments service cannot tie a payer's address to the account's first refresh. It
  needs a relay run by someone else. The claim and first refresh go over QUIC[^quic] and may use a MASQUE proxy (M2).
- **M2**: AzDrive works over any VPN, and a configurable MASQUE proxy (RFC 9298) tunnels its QUIC. Tor[^tor] stays out
  for bulk.
- **M3**: each account has one connection, one device key and one set of resumption tickets.
- **M4**: packs are 4 MiB, and the last one is padded to 256 KiB steps; repository objects are padded to 4 KiB; policy
  `padding` = none, buckets (the default) or full.
- **M5**: commits are debounced a few seconds; small files are packed. There is no cover traffic[^cover-traffic].
- **M6**: member ids are pseudonymous, and **capability grants** exist: `reg_grant.kind` is `member` or `capability`. A
  capability grant is a bearer secret[^bearer-secret] (like a link, but read-write within the grant's role) that the
  grantee's devices present. The server then sees a capability being used, not account B. It is revoked like a link.
- **M7**: link counters and caps only. The one exception is the open log (5.12): signed-in audiences only, off by
  default, and shown to the recipient before opening.
- **M9**: push[^push-notification] is content-free; APNs and FCM still see timing.
- **M10**: Domain Name System (DNS)[^dns] lookups use HTTPS or Transport Layer Security (TLS)[^tls]; our TXT
  records[^txt-record] reveal only the seeds.
- **M11**: the node uses Trusted Platform Module (TPM)[^tpm] measured boot and remote attestation[^remote-attestation],
  so clients can check that a node runs a published reproducible image[^reproducible-build]. `hello` carries
  `attestation`; on hardware without a TPM it is empty and the app says so.
- **M12**: authority requests get only what we hold: pseudonymous ids, sizes, coarse times.

**What stays visible** (stated in the product): a device's address while it transfers, unless it uses a VPN or proxy;
when and how much; how many objects a space has; that an account exists and its quota; a team's size; which accounts
share with which.
- **Which spaces are on screen**: a device's `live` subscriptions tell its home node what is open (5.13).
- **In a call, each other's addresses**: everyone in a direct call sees the others' IP addresses, IPv4 or IPv6, and
  with them a rough location (6.4).
- **IPv6**: Windows, macOS, iOS, Android and most Linux systems use temporary random addresses for outgoing connections
  (privacy extensions[^ipv6-privacy-extensions], RFC 8981; check the Linux defaults per distribution), so the network
  card's address does not show. The network prefix often stays the same longer than an IPv4 address (some German
  providers keep a household's prefix for days or for good), so someone who sees it repeatedly can recognise the
  household.
- **Logging ordered from now on**: a court can order a provider to log one account's addresses from now on. Here that
  takes a new signed release, visible in the transparency log[^transparency-log] (2.20); 3.9 says how such an order is
  handled.

**Who else sees what** (the processor list, published at `azlin.io/legal/subprocessors`; business customers are told
30 days before a change; check each legal basis):
- **Storage providers** see ciphertext on disks and traffic, for every account. Where and basis:
  EU.
- **Hetzner Storage Box** sees the ciphertext of the off-site copy, for every account. Where and basis: EU.
- **Turso Cloud**[^turso] sees control data (nodes, prices, `accounts`, `biz` (payer data)), for every account. Where
  and basis: an EU region (check).
- **Fly.io**[^fly-io] sees the browser users' IP addresses at `drive.azlin.io`'s bridge, and the static `mail.azlin.io`,
  for browser users. Where and basis: EU regions; a data-processing agreement with Fly.
- **Payment providers (Stripe, GoCardless; Apple and Google for store purchases)** see payer data, for payers. Where
  and basis: their own controllership plus agreements.
- **Apple and Google push** see sealed push tokens and the timing of pushes, for phones, including self-hosted
  clusters' (Azlin's push relay). Where and basis: the relay stores and logs nothing.
- **Cloudflare**[^cloudflare] sees everything a customer's own Workers[^cloudflare-worker] handle, for that customer.
  Where and basis: the customer's own account and processor, not Azlin's.

**Further points**:
- Business accounts get a **data-processing agreement** (General Data Protection Regulation, GDPR[^gdpr], Art. 28),
  accepted at checkout, with this list and with standard contractual clauses[^standard-contractual-clauses] where data
  leaves the EU.
- **Self-hosted clusters** use Azlin's push relay, so Azlin processes their phones' push tokens; their terms say so.
- No relay service sees calls or approvals: calls are direct (6.4), approvals travel through the cluster (2.19).

### 5.16 Derived data and on-device search (storage hooks only)

Storage provides the pointer's `derived` field and the `derived` pack class. Search data then syncs without the files
and can be dropped and recomputed. Everything else is the apps' (6.7).

### 5.17 Erasure and the user's rights

**Roles** (check): Azlin is the controller[^controller-processor] for account data (pseudonymous ids, registry metadata,
the payer side in `biz`). For business accounts, the business controls its members' content and Azlin is its processor,
under the data-processing agreement (5.15).

**Deleting an account on request** (General Data Protection Regulation, GDPR[^gdpr], Art. 17):
1. The owner signs `account_delete` in the team log with a passkey, from the app's Privacy screen; for a business, the
   admin quorum[^quorum] signs, each with a passkey. An unpaid account never comes here: it can be read and not written.
2. The account goes to `deleting` for a 14-day cool-off: it reads but cannot write, every member and admin is told, and
   one owner, one admin or the paper code alone can stop it.
3. Then the metadata group purges it: retention ends early for this account, except legal holds[^legal-hold] and
   compliance locks, which a legal obligation keeps (Art. 17(3)(b), (e)); those spaces are purged when the hold or lock
   ends.
4. The registry rows go, and the ids of the spaces, links and requests name no account any more. The team log is
   append-only and hash-chained[^hash-chain], so its entries stay, but their
   `sealed` fields (names, emails) become unreadable everywhere, on devices and in the off-site copy: they are encrypted
   under the key of the names (`reg_wrap` kind `names`), and deleting that key shreds them[^crypto-shredding].
5. Backups: Raft[^raft] snapshots[^snapshot] and the off-site copy age out within 30 days (est.). A deletion journal,
   kept in the metadata group and in every snapshot, is replayed after any restore, before a server answers anybody. An
   erased account that the copy still has is closed at once. When its signed deletion is younger than the copy, the
   operator says it again with a signed order, which counts only for an account in the journal. So a restore never brings
   an erased account back.
6. `biz` keeps payment and invoice records for the statutory retention (8-10 years, AO §147 and HGB §257[^ao-hgb];
   check); they cannot be linked to the account.

**Unpaid accounts and the cold archive** (6.10 V7): the archive keeps data only while the owner may still come back, at
most 10 years, as the terms say at signup. The owner can ask for deletion at any time, and the steps above apply to the
archive too.

**Other rights**:
- **Access** (Art. 15): the apps show everything the user owns; the server-side metadata about an account comes as a
  JSON export from the Privacy screen.
- **Portability**: "export everything, decrypted" (8.5).
- Requests are authenticated by device signatures, never by email.

---

## 6. Apps layer

### 6.1 Principles

- **Every string of every app is translated** with Fluent[^fluent]. Each app has a Language setting.
- **Apps report at most one health number.** The only health figure an app may share is `client_health`, a single byte.
  Apps send no other telemetry[^telemetry] (rule R4 of 5.15).
- **Client apps keep user data as files in spaces**: mail, events, contacts, notes, chat history and recordings. Search,
  transcription, reminders and notifications run on the devices.
- **Services exist only where a server must act.** Each service is a separate product with its own database. A service
  never runs on a storage node, runs and is tested on its own, and does not need storage at runtime (rule 5 of 1.2).
- **File or row**: data takes one of three forms.
  - **A file** (sealed[^sealed-object] objects in a space) holds data that only users must understand: durable user
    content that needs history, retention, export or offline use, with conflicts resolved per item.
  - **A row in the service's own database** holds data that the server must read, or act on without a user's device:
    routing, uniqueness, rendezvous[^rendezvous-service] and presence, enforcement, billing, and ephemeral state with a
    time to live (TTL)[^ttl].
  - **An append log**[^append-log] **of sealed records** (5.13) holds streams that users own and that grow
    continuously: chat, audit and mail markers.
- **Where each app's data lives**:
  - **Mail**:
    - Messages (`.eml`[^eml]) and folders are files in the mail space (exists).
    - The read, flag and label markers are records in the mail space's append log.
    - An incoming message waits as an AZD2 drop, written through the mailbox's request, until a device files it.
    - Domains, recipient routes, aliases, lists and the per-mailbox request ids are in the ingress's[^mail-ingress] own
      store: the Worker's[^cloudflare-worker] database on the user's account, or Stalwart's[^stalwart] configuration.
    - Spam verdicts and the SPF[^spf], DKIM[^dkim] and DMARC[^dmarc] results are headers inside the sealed drop.
    - IMAP[^imap] UIDs (unique message identifiers) are local state of AzMail's bridge (exists).
  - **Calendar**:
    - Events and calendars are files (exists).
    - Free/busy information for other people lives in a separate availability space, behind a link or a grant. A grant
      on the calendar space would hand over its key.
    - Invitations to outsiders are sent as iMIP[^icalendar] through the sending relay[^sending-relay] (6.3).
  - **Contacts, notes and tasks**: cards, notes and tasks are files (exists).
  - **Meet**:
    - Rooms (id, code, access rule, schedule (org mode only)) are in the meet service's database (6.9).
    - Call tickets and presence are in the meet service's database, with a TTL.
    - Media goes peer to peer and is never stored.
    - Recording, transcript and summary are files in the team's meetings space, written by the owner's device.
  - **Chat**:
    - Each conversation is one space, of kind `conversation`.
    - Messages are in the conversation's append log, sealed under the space key and signed[^digital-signature] per record.
    - Typing indicators, read receipts and presence go peer to peer.

### 6.2 How services are built and where they run

**As much as possible is written in Rust**, so that a bare-metal[^bare-metal] server and a Worker[^cloudflare-worker]
share the same code.

- **Each service has one sans-io[^sans-io] Rust core** that holds every rule and decision: requests go in, effects come
  out.
  - The core's ports[^ports-and-adapters] are Rust traits[^rust-trait]: an SQL executor (one SQLite[^sqlite] dialect for
    D1[^cloudflare-d1], libsql[^libsql] and SQLite), a clock, randomness, outbound HTTP, **crypto**, a signer, and the
    storage client where a service uses one.
  - The core runs in `cargo test` with fake ports.
  - The token server works this way: `azlin-token` builds as a Worker and as `azctl token`.
- **Adapters** connect the core to a runtime:
  - **`worker`** wraps workers-rs[^workers-rs]: the fetch, scheduled and **email** handlers (`#[event(email)]` since
    worker 0.8.4, so there is no JavaScript entry), D1 and KV[^workers-kv]. It runs on Cloudflare[^cloudflare], in the
    user's account or in Azlin's account for the public meet service.
  - **`native`** wraps tokio, hyper/axum[^tokio-hyper-axum], SQLite or libsql, and noq[^noq]. It runs on a virtual
    machine (VM)[^virtual-machine] or server over SSH[^ssh], on-premises, or on Azlin's machines.
  - **`wasix`** is the native adapter built for WASIX[^wasix]. It runs on Wasmer Edge[^wasmer-edge], the WebAssembly
    (wasm)[^webassembly] target where UDP[^udp] is needed.
  - **`component`** wraps `wasi:http` and `wasi:sockets` (WASI[^wasi] 0.3). It runs on wasmCloud[^wasmcloud] and
    Wasmtime[^wasmtime] (kept, not planned for deployment).
- **One conformance suite**[^conformance-suite] runs against every adapter: the core's tests, plus black-box
  tests[^black-box-test] against `workerd`[^workerd] locally, against the native binary and against Wasmtime.
- **Which adapters each service uses, and who runs it**:
  - **Meet service** runs on both adapters (`worker` with D1, and `native`). Azlin runs it publicly at `meet.azlin.io`; the
    customer runs it in org mode.
  - **Mail ingress**[^mail-ingress] runs only on `native`, as `azlin-deliver` next to Stalwart[^stalwart]. The customer
    runs it.
  - **Mail sending relay**[^sending-relay] runs on `worker` (Cloudflare Email Service, the default) and, on `native`, as
    Stalwart submission or a typed SMTP[^smtp] relay provider. The customer runs it.
  - **Short-link service** (8.7) runs on both adapters. The customer runs it.
  - **Identity service** runs on both adapters. The customer runs it.
  - **Key agent** runs only on `native`, never on `worker`, because a Worker secret is readable by anyone who can deploy
    to the account. The customer runs it.
  - **Directory sync agent** (LDAP[^ldap])[^directory-sync-agent] runs only on `native`, inside the company network. The
    customer runs it.
  - **Company relay** (3.7, open question) runs only on `native`, because `worker` has no UDP. Companies run it.
  - **Payments** runs only on `native` (native only, storage layer). Azlin runs it.
  - **`drive.azlin.io`, page and bridge** (6.11) runs only on `native` (Fly.io[^fly-io]), because the bridge needs UDP.
    Azlin runs it.

**Degrading alone**:
- When storage cannot take a message, the mail ingress makes the sender retry (a temporary failure, 6.3), so senders
  retry for days.
- A meeting goes on peer to peer while the meet service is down; only new joins need the service.
- Chat falls back to peer history.

### 6.3 Mail

Azlin never runs mail. The SMTP[^smtp] side runs on the customer's infrastructure. Azlin supplies the software and the
installer, and storage holds the sealed[^sealed-object] result.

**AzMail reads the drive, not IMAP[^imap].** AzMail works on the mail space directly, through the native protocol, end to
end[^end-to-end-encryption]. The space holds `mail/<Folder>/<stamp>-<hash>.eml` and the markers (the format `azul-mail`
uses). IMAP, POP3 and SMTP exist only for other mail programs, through AzMail's bridge on
127.0.0.1[^loopback-address]. The bridge exists for IMAP, SMTP submission, WebDAV, CalDAV[^caldav] and
CardDAV[^carddav]; POP3 to be added[^pop3]. Apple Mail and Outlook keep end-to-end encryption that way.

**AzMail in the browser**: `mail.azlin.io` serves the same AzMail, built for WebAssembly (wasm)[^webassembly], as static
files. It is a front end only, like the desktop app. The user signs in to their own mail (the mail space in their
storage, and their own sending relay[^sending-relay] and ingress[^mail-ingress]) by the QR scan of 6.11. The bridge that
this page needs for UDP[^udp] runs on the customer's server, never on Azlin's. Azlin runs no mail.

**Inbound: one ingress type, which the customer owns**, as a typed provider. One way in means one format to keep safe,
and no token of another company on a person's computer:
- **`stalwart`**:
  - The customer has one or two servers, for example Fly.io[^fly-io] machines or virtual machines
    (VMs)[^virtual-machine], with a public IPv4 address and port 25[^port-25] open, and SSH[^ssh] or API access.
  - What runs is upstream Stalwart Community[^stalwart] (AGPL-3.0[^agpl], unmodified) as the MX[^mx-record], plus
    `azlin-deliver`.
- **none**: AzMail only. There is no mail on this domain; AzMail can still use existing IMAP accounts.

**The two-key design.** The ingress holds only the mailbox's **public** request key (the existing AZD1 "drop key":
X25519[^x25519] + HKDF[^hkdf] + AES-256-GCM[^aes-256-gcm] through Web Crypto[^web-crypto]). The ingress can encrypt but
never decrypt, and only the mailbox's devices hold the private half.
- So the sealed message is safe wherever it waits. The ingress holds no storage credential beyond the upload-only request.
- **Who may drop mail into a mailbox**: only the customer's own ingress, proven by two things the node checks, so a
  third party cannot fill someone's storage:
  - **A secret that only the ingress and the storage know**: the mailbox's request id (~128 random bits), created by
    the admin's device and stored in the ingress's routing table and in `reg_request`.
  - **A signature**[^digital-signature] **by the ingress's own key**: at install, AzWorkspace registers the ingress's
    Ed25519 public key[^ed25519] in the request (`reg_request.writer_pub`), and every drop is signed with it. A leaked
    request id alone is useless, and so is the key alone.
  - Revoking either one (rotating[^key-rotation] the request, or replacing the key) cuts the ingress off at once. Quotas, caps and
    `max_bytes` per request limit the damage from a compromised ingress.
  - **IP allow-lists are not the authentication.** At most, a node may use a list of the ingress host's addresses as an
    extra filter, where the ingress runs on a fixed IP. Such a list is stored as operator-visible infrastructure, never as
    a customer's address.
- **Transport: the ingress itself speaks UDP.** It writes its signed drops straight to the storage nodes over
  QUIC[^quic], with no hop in between. So Stalwart runs on a Fly.io machine or any VM from which UDP can go out, with
  Azlin's add-on next to it (below).
- **When storage cannot take a message**, the sender must retry and must never get a bounce[^bounce]: the add-on lets
  Stalwart answer with a temporary failure (below).

**`azlin-deliver`, the Stalwart add-on.** It is a small Rust program from Azlin that runs next to Stalwart and connects
Stalwart to storage over UDP. Stalwart receives the mail; `azlin-deliver` encrypts it and writes it into the mailbox. It
is a separate process, so Stalwart stays unmodified and Azlin's code stays outside Stalwart's AGPL licence.
- **Default path: Stalwart's MTA[^mta] hook at the DATA stage**[^smtp-data-stage] (HTTP and JSON).
  - It seals the message in RAM to the mailbox's request key and writes the drop through the request, directly over
    UDP.
  - After the storage receipt it answers `discard`: Stalwart tells the sender 250 and keeps no
    copy[^smtp-reply-codes]. (Its `accept` means "continue", and Stalwart would then queue and deliver the message
    itself, plaintext on disk.)
  - On a storage failure the hook fails, and with `tempFailOnError` Stalwart answers 451, so the sender retries.
  - No local delivery is configured, and the hook's timeout is above the storage write's 99th percentile
    (p99)[^percentile] (est.).
  - **No plaintext queue forms on the customer's disk.**
- **Fallback for other MTAs**: an LMTP[^lmtp] listener (RFC 2033[^rfc]) that seals the same way. The MTA has queued the
  mail first, so plaintext can wait in its queue during a storage outage. That is why the hook is the default.
- Stalwart's SPF[^spf], DKIM[^dkim], DMARC[^dmarc] and ARC[^arc] results and its spam verdict become headers inside the
  drop. AzMail's local model files the message into Inbox or Spam (exists). In this mode Stalwart keeps no mailbox.

**Routing**: each ingress has one store, holding the aliases, shared mailboxes, lists and per-mailbox request ids. It is
Stalwart's configuration.
- Shared mailboxes (`support@`) are mail spaces granted to a group.
- Lists (`team@`) deliver into one group-granted space.
- After setup, AzWorkspace edits the routing through the ingress's admin API, authenticated by an admin's member
  assertion. It needs no Cloudflare token[^api-token] for that.

**Outbound**:
- **The sending relay holds the domain's DKIM key; devices never do.**
  - **Cloudflare path**: Cloudflare Email Service, used from the user's Worker (Workers Paid, $5/mo), is **the default**
    for a workspace on Cloudflare. The service is in beta, with a conservative daily quota for new accounts and at most
    50 recipients a message. A workspace that outgrows these limits moves to the server path.
  - **Server path**: Stalwart's submission relay (port 587), or a typed SMTP relay provider.
- Devices hand a message to the relay, authenticated by a **member assertion**. The relay checks that the `From` address
  is one of that member's addresses.
- Offboarding ends the assertions, so the person who left cannot send. **No DKIM rotation is needed** at a
  sender's offboarding.
- On the Stalwart path the relay rotates its own DKIM keys on a schedule, with unique selectors[^dkim-selector]. On
  Cloudflare's path Cloudflare sets up SPF, DKIM and DMARC itself; on an SMTP relay provider's path the provider does.
- **An abuse brake**: the relay limits each member's sending per hour and per day (from policy). It holds a burst (100
  recipients in 10 minutes (est.)) until an admin confirms.
- **Personal accounts** (open detail): the relay is also the default. Direct delivery from the device stays a fallback
  where the user chooses it.
- **Compliance journal (optional)**: both the ingress and the sending relay seal a copy of every message to the
  company's compliance key.

**OpenPGP[^openpgp] and S/MIME[^smime] in AzMail** are on by default. Azlin hosts no mail and no keys. OpenPGP adds the
following on top of the sealing above:
- **Inbound from an ordinary sender (Gmail, Outlook)**:
  - Without OpenPGP, the ingress sees the plaintext in RAM, then seals it (AZD2).
  - With OpenPGP, the same happens: OpenPGP cannot help when the sender does not use it.
- **Inbound from a sender who encrypts to our key**:
  - Without OpenPGP, this is not possible.
  - With OpenPGP, the ingress, Cloudflare and Stalwart see only ciphertext, and only the member's devices can read the
    body.
- **Outbound to a recipient with a key**:
  - Without OpenPGP, the relay and the recipient's server see the plaintext.
  - With OpenPGP, AzMail encrypts on the device before the relay, and only the recipient can read the message.
- **Proof of who sent it**:
  - Without OpenPGP, DKIM proves "this passed through example.com's server".
  - With OpenPGP, there is also a signature by the person's own key, "Alice wrote this", which any OpenPGP client can
    check.
- **The library** is rPGP[^rpgp] (the `pgp` crate[^crate]; MIT or Apache-2.0, check).
- **Keys**: AzMail creates one OpenPGP key per address (one drive may hold many mailboxes) after one question to the
  user, or imports a key. The private key is sealed in the user's mail space and syncs to the user's devices only. It is
  protected like every other key, by the device keychain[^keychain] and the space, with no passphrase and no export
  step. It is escrowed[^key-escrow] if the member is managed.
- **Sending**: AzMail signs and encrypts the message (PGP/MIME[^pgp-mime], RFC 3156) before it reaches the relay, which
  only transmits it. Outgoing mail carries the Autocrypt[^autocrypt] header.
- **Receiving**: AzMail decrypts and verifies on the device. The ingress keeps sealing every message (AZD2), so
  Stalwart's own encryption at rest is not needed on that path. AzMail's bridge decrypts PGP mail for other mail
  programs.
- **Publishing the keys** happens on the customer's own infrastructure. AzWorkspace sets it up, automatically when PGP is
  on:
  - **WKD** (Web Key Directory)[^wkd] publishes keys at `https://openpgpkey.<domain>/.well-known/openpgpkey/...`. A small
    static Worker on the customer's Cloudflare account serves it, or Stalwart's host does.
  - DNS `OPENPGPKEY` records[^openpgpkey] (RFC 7929) are published where the zone has DNSSEC[^dnssec].
  - Keys are optionally published at keys.openpgp.org, which verifies the address by mail.
  - Personal users with an outside address (Gmail) use keys.openpgp.org and Autocrypt only.
- **Finding keys when writing** happens silently in the background, in this order: Autocrypt state, then the recipient
  domain's WKD, then DNS `OPENPGPKEY`, then keys.openpgp.org. A contact card says "Encryption: ready" or "not
  available".
- **S/MIME** as well: AzMail reads, verifies and decrypts S/MIME, and encrypts to a recipient whose certificate
  arrived with a signed mail. Certificates for the customer's own addresses come from a certificate
  authority[^certificate-authority] (CA): a paid add-on through a typed CA provider in AzWorkspace (check which CAs issue
  automatically), never from Azlin. Their private keys live like the OpenPGP keys.
- **When to encrypt**: AzMail aims to be as secure as possible, but only when the recipient can really read the mail.
  - **Automatically** when there is evidence that the recipient's mail program decrypts by itself: an Autocrypt header
    preferring encryption, an encrypted or signed mail from them before (OpenPGP or S/MIME), a provider known to
    decrypt automatically (Proton[^proton] and the like, a list shipped with the app), or an Azlin user;
  - **Normally** when no key exists; the secure link stays one click away;
  - **Ask the sender**, in a short box in plain words, when it is unclear: a key without that evidence, some recipients
    able and others not, or a key that changed recently. The box looks like this:

    ```text
    Send this encrypted?
      ✓ Anna     opens encrypted mail by herself
      ? Ben      has a key, but his mail app may not open encrypted mail
      ✗ Carla    cannot read encrypted mail

    [ Encrypt for Anna and Ben, secure link for Carla ]   [ Send without encryption ]   [ Cancel ]
    [ ] Remember for these people
    ```

  - **When both methods work**, AzMail uses the method the recipient last used with us; otherwise OpenPGP for private
    addresses and S/MIME where they signed with S/MIME.
  - **Signing** happens only when the recipient can verify it.
- **Encryption is a state, not a task**: the compose window shows a lock that turns on by itself, with a one-line reason
  when it cannot ("Anna has no encryption key"). The sign and encrypt toggles sit under "Advanced".
- **A key is checked in plain words**: with six words, or with a QR code in person, never with hex
  fingerprints[^key-fingerprint]. A changed key gets a calm warning ("Anna's key changed, perhaps a new device"), not a
  blocked mail.
- **Someone without PGP or S/MIME**: "Send securely anyway" puts the message and its attachments into an end-to-end link
  (5.12), protected by a password that the sender shares another way. The recipient gets a plain mail with the link and
  reads it in `drive.azlin.io`, with no account needed. Replies come back through the link's upload option.
- **Other PGP users**: dragging a `.asc` file[^asc-file] onto a contact imports the person's key. Protected
  headers[^protected-headers] hide the subject. Inline PGP[^inline-pgp] from old clients is read, never written.
- **Leaving a company**: offboarding (7.11) revokes the person's key and removes it from the WKD.
- **DKIM**: the sending relay signs every outgoing message with the domain key. DKIM proves the domain, not the person,
  and receivers check it automatically. SPF, DMARC, MTA-STS[^mta-sts] and TLS-RPT[^tls-rpt] are kept, plus DANE[^dane]
  where the DNS provider supports DNSSEC.
- **Metadata is visible.** SMTP servers on the way see the envelope (sender, recipients), the date and the size. Header
  protection (protected headers) can hide the subject, but only from clients that support it.
- **Storage format**: mail in storage can stay AZD2-sealed, or be stored as OpenPGP messages so that any OpenPGP client
  can read the `.eml`. AzMail and AzMail's bridge decrypt either way.
- **The limit**: end-to-end protection only reaches people who use OpenPGP or S/MIME: other Azlin workspaces, Proton,
  Thunderbird, S/MIME companies and a few others. Most recipients have no key, so for a confidential mail the main path
  is the secure link above.

**The Stalwart installer** lives in AzWorkspace, not in azctl or AzMail. It performs these steps:
1. Check the host: operating system (OS), ports 25 and 443 reachable, reverse DNS, blocklists. Port-25 unblock tickets
   and PTR[^ptr-record] records are guided manual steps.
2. Install the pinned, checksum-verified Stalwart release and `azlin-deliver` as services. Security updates follow within
   the pinned major version; major versions move only with Stalwart's migration tool.
3. Configure domains, the MTA hook, TLS[^tls] (Stalwart's ACME[^acme]), DKIM (Stalwart rotates its keys), submission, and
   the DNS records (MX, SPF, DKIM, DMARC, MTA-STS, TLS-RPT) through the customer's typed DNS provider.
4. Create the mailbox requests (signed by the admin's device) and hand them to `azlin-deliver`.
5. Redundancy: two servers, two MX records (priorities 10 and 20).

**Optional on the same servers** (the customer's choice): Stalwart in mailbox mode, for phones' built-in mail apps (IMAP,
POP3, CalDAV, CardDAV). This gives up end-to-end encryption for that mailbox on the customer's own server. It is labelled
as such and is off by default; AzMail needs none of it. Stalwart's OpenPGP/S/MIME encryption at rest leaves headers
readable and needs PGP on the phone.

### 6.4 Meet

The meet service is `cf-workers/meet` (rooms, codes, signed[^digital-signature] member records, knocking and admission,
sealed[^sealed-object] room keys, iroh[^iroh] tickets), moved to a Rust core. AzMeet's client side is Rust (`azul-meet`),
so the signature rules and test vectors are one shared crate[^crate]. The server never holds a key that opens a name or a
message.

- **public** mode runs at `meet.azlin.io` and is AzWorkspace's default. Anyone with the link can join a room, with no
  login. A short code lets someone knock, and a member admits them.
- **org** mode runs at `meet.<domain>`. AzWorkspace installs it as a Worker[^cloudflare-worker] on the user's
  Cloudflare[^cloudflare] (D1[^cloudflare-d1]) or on the user's server. Whoever the rules allow can join a room.

**Org mode is access control**, answered without storage access:
- **Is this device in the company?** The device presents a **member assertion** (5.11). The service checks the assertion
  against the cluster anchors and the account id set at install.
- **May it create rooms?** The install's rule decides: every member, or chosen groups (taken from the assertion's
  groups).
- **May it join this room?** The room's rule decides. The rule is chosen when the meeting is scheduled: anyone with the
  link; members only; chosen groups; or members plus guests.
- **Is a participant external?** A participant with no assertion for this account is external.
- **Who admits a guest?** Knocking: a member admits the guest (exists).

Further rules of the meet service:
- **Clients verify participants themselves.** Before sealing room keys to a participant, a client checks that
  participant's member assertion. The service's "external" badge is advisory. So whoever controls the user's Cloudflare
  account cannot make an attacker look internal.
- **What the service stores**:
  - In public mode: only the room id and tickets with a TTL[^ttl] that carry **only the iroh node id**.
  - In org mode: also the schedule, the access rule and host member ids.
  - Rate limits are keyed in memory, not in `sha256(ip)`[^sha-256] rows.
  - Device keys are per room, so a public service cannot build a co-membership graph[^co-membership-graph].
- **No media server.** AzMeet culls on the device: it sends nothing that nobody displays, and sends everything else only
  at the size of its tile. It then routes through a backbone of the call's best-connected participants, sized with the
  room (`azul-meet`'s `routes.rs`). More participants add forwarding capacity rather than load.
- **Direct connections only**: no relay is run by Azlin or n0[^n0].
  - **The meet service exchanges addresses, never media.** Participants send it their candidate addresses (local, the
    public IPv4 the service observes, and IPv6). The service holds them in memory only, passes them to the
    room's other participants and never stores them (rule R1 of 5.15).
  - Peers dial each other at the same moment, which opens the NAT[^nat] and firewall mappings on both sides: **IPv6
    first** where both have it, then IPv4 hole punching[^hole-punching].
  - A pair that still cannot connect routes through another participant who reaches both (the backbone above). A call
    between two participants who cannot reach each other shows a plain message ("Your networks don't allow a direct
    call") instead of failing silently.
  - iroh coordinates its own hole punching through its relays. Whether a relay-less endpoint (`RelayMode::Disabled`,
    addresses exchanged out of band) punches reliably, or the meet service must drive the simultaneous open itself, is a
    build task (check).
  - A company may run its own iroh relay for its own calls (org mode); Azlin runs none.
- **Calls in the browser** (`meet.azlin.io`) use no WebRTC[^webrtc] and no STUN[^stun] servers of Azlin's own. A browser
  cannot send UDP[^udp] and, with WebTransport[^webtransport], can only dial out, never accept a connection ([WebTransport
  explainer](https://github.com/w3c/webtransport/blob/main/explainer.md)); iroh in the browser is relay-only today
  ([iroh](https://docs.iroh.computer/languages/wasm-browser)). The nearest design without WebRTC has three steps:
  1. **Browser to a native participant, directly**: the native app (desktop or phone) listens for WebTransport with a
     self-signed certificate, and the meet service passes its address and the certificate's hash to the browser, which
     dials it with `serverCertificateHashes` (certificates last at most 14 days, so the app makes a new one per call).
     This works whenever the native side is reachable, a public IPv6 address usually being enough. The native
     participant then forwards for the browser, as a backbone peer does (above).
  2. **Browser to browser**: through any native participant of the call that both reach (step 1).
  3. **Only browsers, none reachable**: through the bridge that served the page (6.11), over its
     WebSocket[^websocket], as the last resort; for a white-label[^white-label] workspace that is the customer's own
     bridge (8.7).
  - Not used: WebRTC. Its direct path without a STUN server works only where both browsers have reachable IPv6 addresses
    and camera or microphone permission (without it, browsers hide their addresses behind mDNS[^mdns] names). A
    customer's add-on could offer WebRTC later (check).
  - Firefox's support for `serverCertificateHashes` is still tracked as open (check per browser).
- **What participants see of each other**: everyone in a direct call sees the others' IP addresses, and with them a
  rough location. In company calls that is usually acceptable. Before a public call with strangers, AzMeet tells each
  participant that the others can see their network address (5.15).
- **No chat tables** (chat is in spaces, 6.5). The meet service holds no team-log copy, gets no push from AzWorkspace and
  does no pull from storage.
- **The calendar event** is a file in the user's drive, carrying the room id and link (exists: `meet_rooms`). AzCalendar
  and AzMeet create rooms at the workspace's meet address (`meet.azlin.io` by default).
- **Recordings and transcripts**:
  - The owner's device records and transcribes with a local model.
  - The transcript and summary go as documents into the team's meetings space (`meet/<room>/`).
  - Optionally, the owner's AzMail mails the summary to the invitees through the sending relay[^sending-relay], for those
    who were not there.

### 6.5 Chat

- **AzChat is AzMeet's code**: the same app and transport, with the workspace's members and groups (7.2) as the company
  directory. A call is a conversation with media.
- **Every conversation is a space.** A direct message, a group of three and a company-wide channel differ only in
  members (grants, often to a group such as "everyone").
- Members create conversations by policy through the space chain (5.9). Removing someone rotates[^key-rotation] exactly
  the conversations they were in, through group keys where the grant is to a group.
- **Messages** are records in the conversation's append log[^append-log] (5.13), sealed[^sealed-object] under the space
  key and **signed by the author's device**[^digital-signature], so that no member can forge a colleague's message.
  Threads, reactions and edits are records too.
- **Delivery**: records are delivered peer to peer at once over iroh[^iroh] where peers reach each other directly (no
  relays, 6.4). Peers are found through their devices' iroh ids, which are published inside the space. Otherwise records
  are delivered through the append log.
- **History**: `history = full` or `forward` per conversation. Search runs on the device; retention, legal
  hold[^legal-hold] and export come from storage.
- **Transparency**: whether the company can recover a conversation follows its members. The conversation is
  escrowed[^key-escrow] only if every member is managed, and the app shows it.

### 6.6 Calendar, contacts, notes, tasks

- Calendars, contacts, notes and tasks are files in spaces (exists). They are shared by spaces and links. CalDAV[^caldav]
  and CardDAV[^carddav] go through AzMail's bridge (exists).
- **Personal calendars** live in the member's space; **team calendars** live in spaces granted to groups.
- **Resource calendars** (rooms, equipment) are spaces owned by a group. A booking is a
  compare-and-swap[^cas] on the resource's index, so the first writer wins. A booking is signed by its
  booker[^digital-signature], and only the booker or the resource's manager may cancel it.
- **Free/busy**: an availability object in a separate availability space, readable by members and, by policy, by
  outsiders.
- **Delegation**: an assistant with editor rights edits the manager's events. Invitations go out with the manager as
  `ORGANIZER` and the assistant as `SENT-BY` (RFC 5545[^icalendar]).

### 6.7 On-device intelligence (an app feature; storage hooks in 5.16)

Searches such as "Photos of the dog at the beach", text in screenshots and "Paris 2024" need the decrypted file, so they
run on devices.

**Extractors** (the models are chosen at build time, and their licence is checked):
- **Image embedding**[^embedding] (CLIP/SigLIP[^clip] family; a mobile variant) outputs 512-768 dimensions, int8[^int8].
  Its size is ~0.5-1 KB.
- **Caption** (small vision-language model[^vision-language-model]) outputs one or two sentences. Its size is ~200 B.
- **OCR and document text**[^ocr] outputs text with positions. Its size is 0-50 KB.
- **Labels, EXIF[^exif] and place** (offline reverse geocoding[^reverse-geocoding]) output ids, date, camera and city.
  Their size is ~100-300 B.
- **Faces** (opt-in) output boxes, embeddings and clusters, with names only from the user. The size is ~1 KB per face.
- **Audio and video** output a transcript and key-frame embeddings. The size is variable.

Further rules:
- **A derived record** is CBOR[^cbor] sealed[^sealed-object] with `K_seal`: version, the content's BLAKE3[^blake3] hash
  (so copies reuse it), extractor, model, device, time, payload. Records go into `derived` packs.
- **Models ship with the app**, not in the storage release chain. `model_id` is the hash of the artifact. Devices
  recompute lazily when a model changes.
- **Who computes**: the device that added the file, or another one after a day when nothing is there. Two that do it at
  once cost some work and no data: the second one leaves its own out when it goes on from the newer head. Phones
  compute only while charging on Wi-Fi; desktops compute in the background. The runtime (ONNX Runtime, Core ML,
  candle)[^ml-runtimes] is a build-time choice.
- **Search**: each device builds its own indexes from the records it has: flat int8 vectors up to ~100k items, HNSW[^hnsw]
  above that, and tantivy[^tantivy] for full text. The query never leaves the device.
- **Sharing**: derived data belongs to the space, so members of a shared space can search it. Links never carry derived
  records.
- **Policy** has the switches `derived` and `faces`. Faces are off by default for teams and business, because they are
  biometric data (GDPR[^gdpr] Art. 9[^gdpr-article-9]), so each user opts in.
- **Not planned**: server-assisted machine learning (ML). A later option: private nearest-neighbour lookups under
  homomorphic encryption[^homomorphic-encryption] through a relay.

### 6.8 App principals and attested key release

- **App principals**[^principal] (`reg_member.kind = app`) are created by an admin's signed[^digital-signature]
  `app_grant`. The fields are `app_name`, public keys, `scopes` (space, permissions), `expires_at` and
  `attestation_policy`.
  - An app principal authenticates with a non-rotating[^key-rotation] key pair. App principals are revoked like members, and every use
    goes to the audit.
  - App principals are used by continuous integration (CI)[^ci] jobs, by `azlin-deliver` (or plain requests) and by the
    key agent.
  - Mail ingress[^mail-ingress] on Workers[^cloudflare-worker] uses requests, not app principals.
- **Attested key release** (envelope alg 6): a folder is copied, and the key is given only to an enclave[^enclave]. The
  steps are:
  1. An admin's `app_grant` gives CI read access to `projects/site/` for 1 h, releasable to measurement[^measurement] M.
  2. The CI job reads the ciphertext.
  3. The enclave sends its public key plus attestation evidence[^attestation] (SEV-SNP, TDX, Nitro, SGX; the format is a
     field) to an admin device or the key agent.
  4. That device checks the evidence against M and wraps[^key-wrap] the folder's share key to the enclave key.
  5. CI carries ciphertext and an envelope it cannot open; only the enclave opens it.
  - Someone holding the key must be online to wrap it: an admin device, or the key agent under a signed `release_policy`
    (folder, measurements, expiry). Azlin never holds the key.
  - The unit released is a share key (AZS2) or a space key.

### 6.9 Service databases, column by column

Conventions for every service database:
- Every service database uses one SQLite dialect[^sqlite] (D1[^cloudflare-d1], libsql[^libsql] or SQLite).
- Ids are random 128-bit values in base32[^base32].
- Times are unix seconds.
- Rows about people keep day starts. Rendezvous[^rendezvous-service] and nonce[^nonce] rows keep exact times and an
  `expires_at` that a sweep deletes.
- Rule R1 (section 5.15) applies: no client IP addresses.
- Rate limits live in memory.

**Who can read what.** The database lives on the customer's own account (on Azlin's account for `meet.azlin.io`), and
the operator of that account can read it. Everything a member would not want that operator to read is
sealed[^sealed-object]: to the member, to the admins' keys (the service can seal but not open) or to a room key.

Each service database has its own tables. The bullets below summarize them; every table, column and meaning is in
tables.md (6.9, one table per service database).

#### Meet service (rendezvous only)

- **`config`** (one row): the service runs in `public` or `org` mode. Org mode adds the workspace's account, the storage
  cluster's map-key anchors[^trust-anchor] (used to verify member assertions) and the rules for who may create and join
  rooms. The admin member who last changed it is checked by a member assertion with role admin.
- **`room`**: a room has a random id, a unique short knock code and a public key, `invite_pub`, against which knock and
  admission proofs are checked. `kind` is `once` or `recurring`. Public mode stores no schedule, and public rooms expire
  after inactivity. A recurring room's `secret_epoch` is bumped when its link secret rotates (a host's offboarding).
- **`peer`**: a row is keyed by the participant's per-room device key, so devices are not linkable across rooms. It
  holds the iroh[^iroh] node id only (`ticket`). Candidate addresses pass through the service's memory and are never
  stored (6.4). The participant's signature (`sig`) covers room, key and ticket. The row is gone a minute after the last
  heartbeat[^heartbeat].
- **`knock`**: a row is a person waiting at the door. The name they typed is sealed to `invite_pub`, and a host's
  signature admits them.
- **`nonce`**: a row gives replay protection for admin requests.
- The service has no `member`, `room_key`, `key_envelope`, `message` or `rate` table. Chat lives in spaces, call keys
  travel peer to peer at join, and rate limits live in memory.

#### Mail service (the Worker and `azlin-deliver` share it)

- **`config`** (one row) names the workspace's account and anchors; where the ingress's Ed25519[^ed25519] signing key
  lives (a Worker[^cloudflare-worker] secret, or a file on the server); the sending relay[^sending-relay]
  (`cloudflare_email_service`, `stalwart`[^stalwart] or `smtp_provider`, a typed provider); the per-member send limits
  (6.3); an optional compliance key for a sealed copy of every message in and out; and the admin member who last changed
  it, checked by assertion.
- **`domain`**: a domain is `pending_dns`, `active` or `removed`. The DKIM (DomainKeys Identified Mail)[^dkim] key
  itself stays in the relay (Cloudflare or Stalwart); the service stores the relay's current selector (`dkim_selector`
  and `dkim_state`).
- **`mailbox`**: a mailbox is `personal`, `shared` (`support@`) or `list` (`team@`). It names its mail space in storage,
  an upload-only capability[^capability] into that space (`request_id`, a secret only this service and storage know) and
  the key every message is sealed to (`request_pub`). Its state is `active`, `forwarding`, `autoreply` or `rejecting`
  (after an offboarding).
- **`autoreply_text`** of a mailbox is readable by the service, which must send it; the admin sees this when setting it.
- **`address`** maps an address to a mailbox and is `primary` or `alias`. **`send_as`** lists which From addresses a
  member may use (`own`, or `delegate` to send on behalf: the `Sender` header names the assistant); the relay checks it
  against the member assertion.
- **`counter`** holds counts only (per day and mailbox), no message metadata. **`nonce`** gives replay protection for
  admin and sending requests.
- No message, header or subject is ever stored: inbound mail is sealed in RAM and written to storage, and outbound mail
  passes straight to the relay.

#### Identity service

- **`config`** (one row) holds the account and anchors, the service's signing key reference (its public half is in the
  team log's `delegate` entry), `admins_pub` (the keys proposals are sealed to) and `sso_max_age_s` (copied from
  policy).
- **`idp`**: a row is an identity provider (IdP[^idp]) of kind `oidc` (OpenID Connect[^oidc]) or `saml` (Security
  Assertion Markup Language[^saml]). Its client authenticates with `private_key_jwt`[^private-key-jwt] (preferred) or
  `client_secret`, and the row says where that key or secret lives.
- **`subject`**: a row is keyed by `HMAC(service key, issuer || sub)`[^hmac], so a leaked database names nobody. It
  links to a member (null while pending) and is `pending`, `linked` or `suspended`.
- **`scim_token`, `scim_user`, `scim_group`, `scim_membership`**: these tables hold what the IdP provisions through SCIM
  (System for Cross-domain Identity Management)[^scim]. A SCIM token's hash is kept (the IdP holds the token). A user's
  name and email and a group's name are sealed to `admins_pub`. A `scim_group` names its parent group, so that the nested
  groups of the IdP keep their shape, and a `scim_membership` row says whether its member is a user or a group.
- **`proposal`**: a row is a `join`, `move` or `leave` of a person, or a `group_create` or `group_move` of a group of
  the IdP. Its payload is sealed to `admins_pub`, and it is `open`, `approved`, `rejected` or `applied`. It records the deciding admin and the resulting team-log entry.
- **`sync_agent`**: a row is a directory sync agent (`ldap`, Lightweight Directory Access Protocol[^ldap], `google` or
  `keycloak`[^keycloak]) with the key it signs its pushes with.
- **`login`**: a row is an OIDC or SAML flow in progress, with a nonce and a `pkce_verifier`[^pkce]; it expires in
  minutes.

#### Key agent (local SQLite on its own machine)

- **`config`** holds the account and anchors, the agent's app principal, its key reference, its share of the escrow key
  (a handle to an HSM (hardware security module)[^hsm], a KMS (key management service)[^kms] or Vault[^hashicorp-vault],
  or a file) and `policy`, which says which checks let it contribute automatically.
- **`cursor`** holds the last team-log entry it processed.
- **`job`**: a row is a `rotate`, `recover`, `escrow_open`, `suspend` or `release` job for a member, space or group. Its
  state is `waiting_hold`, `ready`, `done` or `failed`, and `not_before` is the end of the hold.
- **`release_policy`**: a row names a space, the enclave measurements[^enclave-measurement] it may release to, an expiry
  and the signed entry that allows it.

#### Directory sync agent (local SQLite inside the company network)

- **`config`** holds the kind (`ldap`, `google` or `keycloak`), the source (the LDAPS URL, Google domain or Keycloak
  realm), the credential and key references, and `identity_url`, the identity service it pushes to.
- **`cursor`** holds the LDAP `usnChanged`/`modifyTimestamp`, Google sync token or Keycloak event id.
- **`seen`** holds, per `external_id`, a hash of the last pushed record, so only changes are sent.

### 6.10 AzDrive's sync engine

The sync engine keeps a folder on a computer and a space (or a folder of one) in step, safely. It is one library
(azcloud-kit's `sync` module). AzDrive and the `azcloud` command line both call it, on macOS, Linux and Windows.

`sync-chaos/` proves the rules:
- It holds 125 scenarios. Each scenario runs against a reference engine and against the unsafe "mutants"[^mutant] it
  must catch.
- Every entry of the sync-bug catalogue (`sync-chaos/catalogue.toml`, 274 entries from the competitors'
  failures) is named by at least one scenario.
- The scenario names of each rule, and for the security rules the mutants each scenario must catch, are listed in
  tables.md (6.10).

**Today's engine** (azcloud-kit `src/sync/`, run by azul-drive's `sync_jobs.rs`) does these things:
- It decides by content hash, never by time.
- Edits beat deletes, and a conflict keeps both versions.
- It checks a file again before it replaces or deletes it.
- The scan never follows a symlink[^symlink] and skips FIFOs[^fifo].
- It has a mass-delete guard, a burst and ransomware guard, cloud-only files and streamed big files.

It polls every 30 s. It lacks a watcher, a journal[^journal], folder identity and the rules below. Its known gaps are F1
to F11, each shown by a scenario run with `--adapter azcloud` (the file and function of each gap and its scenario names:
tables.md, 6.10 gaps):
- **F1.** A file under a local symlinked folder is written through the link. The scan skips the link, but the path
  resolution, `create_dir_all` and the rename follow it.
- **F2.** A missing root counts as an empty folder and is even recreated. So a folder of up to 10 files (the guard's
  minimum) is deleted everywhere, and a mount point holding a stale copy defeats the guard at any size.
- **F3.** An older space head is handled as a reset: nothing is deleted and newer files go up again. That heals a
  restore, but a replayed old head resurrects deleted files and makes conflict copies of everything edited since. The
  rules refuse an unannounced rollback (S15) and heal an announced restore (V3).
- **F4.** Downloads are renamed in without fsync[^fsync] of the file or its folder, so a power cut can leave an empty
  file under the real name.
- **F5.** A local delete is an unlink: there is no local trash.
- **F6.** The scan stats and opens by path after `readdir`. A link swapped in between is followed (a secret can be
  uploaded), and a FIFO swapped in blocks.
- **F7.** `check_path_key` allows `:` and reserved device names. On Windows, `PathBuf::push("C:x")` replaces the path
  and `a.txt:s` writes an alternate data stream[^alternate-data-stream] (from the documented behaviour, not run).
- **F8.** At a fresh pairing, a local file whose bytes match a tombstone[^tombstone] is deleted.
- **F9.** Big downloads spool in the system temp folder, often a small tmpfs[^tmpfs] on Linux.
- **F10.** Keys are compared byte for byte, so a name in NFD (Unicode normalization form D) on a Mac and in NFC (form C)
  on the drive becomes two files[^unicode-normalization].
- **F11.** The off-site copy is never read back, so a gap shows only at restore time.

#### A pass

One pass runs these steps in order:

```
start - recover the journal - check the root - scan (descriptor-relative) - read the space's head and repository
      - refuse a rollback (or heal an announced restore) - check every remote entry and name - plan the merge
      - hold a mass delete / freeze a loop - upload packs - commit the head (head_set; on conflict read, merge,
        retry) - apply here (temp, fsync, re-check, rename; deletes to the trash) - save the base
      - publish the problem list
```

- **A1. The base.** The base is a state database in the device's state folder (SQLite[^sqlite], mode
  0600[^unix-file-mode], never inside the root).
  - Per file it keeps the remote key, the local spelling, the content hash, size, executable bit, and mtime[^mtime],
    ctime[^ctime], inode[^inode] and device.
  - Per pairing it keeps the root's id, the last head version seen and the restore epoch[^epoch].
  - A file whose size, mtime, ctime and inode are unchanged keeps its hash. Anything else is hashed again.
- **A2. The watcher is a hint.**
  - FSEvents, inotify or ReadDirectoryChangesW[^file-watcher] wake a pass for the changed folders.
  - Remote changes arrive as `watch` events (`head_changed`), with no polling.
  - A full rescan runs at start, after wake, after any watcher overflow or error, and every 15 minutes.
  - The start scan finds changes made while the app was closed.
- **A3. Three-way merge per file**[^three-way-merge] (base, here, drive) on content identity: hash, executable bit, or
  link target.
  - A delete on one side and a new file with the same bytes on the same side is a move, on both sides (no trash, no new
    upload).
  - Folder renames compose by folder identity (a node id in the repository).
- **A4. A journal** records every multi-step change before it starts: a download into its temp file, a conflict (copy
  uploaded, local rename, download), a move into the trash, a two-step case rename. At start, recovery finishes or rolls
  back what a crash left.
- **A5. Atomic download.**
  - The engine writes the download into a temp file in the target's own folder (the same filesystem, never the system
    temp folder) while hashing it.
  - If the hash does not match, the engine removes the temp file.
  - Otherwise it fsyncs the file, checks that the target is still as scanned, renames the temp file in[^atomic-rename]
    and fsyncs the folder.
  - The old version is whole until the rename.
- **A6. Upload of a file that holds still.**
  - The engine runs fstat[^fstat] before reading, hashes while reading, and runs fstat after (size, mtime, ctime, link
    count).
  - The result must equal what the scan hashed. A file deleted while it is read is not committed.
  - A file modified within the settle period (2 s) is taken once it is quiet, and is never a delete meanwhile.
- **A7. Commit.**
  - The engine commits the packs first, then the signed entry of the space's log (5.9), then the head by
    `head_set`[^cas] with the expected version.
  - A lost race reads the head again, merges again and retries. Packs already stored stay.
  - The repository names its format features, and a client that does not know one changes nothing.

#### Conflicts

- **C1. Never overwrite.**
  - When both sides changed, the drive's version (the first committer) keeps the name.
  - This side's version becomes `name (conflict <device> <YYYY-MM-DD>).ext`, then ` 2`, ` 3`, never reusing an existing
    copy's name, and the copy syncs to every device.
  - A file against a folder of the same name keeps both, and both devices list it.
- **C2. An edit beats a delete**, in either order, and a new file in a deleted folder survives.
- **C3. No last-writer-wins[^last-writer-wins] and no time-based decision.**
  - A clock a year off changes the conflict copy's date, never which version survives.
  - Repeated edits from one device never produce a conflict.
- **C4. A first sync of two non-empty sides is a union.** Same bytes agree, different bytes become a conflict copy, and
  nothing is deleted (no mirror mode).

#### Deletes

The core rule (D6) is that an incomplete read is never a deletion.

- **D1. A mass-delete breaker[^circuit-breaker] that cannot be bypassed.**
  - A plan is held for the user when it deletes more than 10 files and more than half of the folder, or every file of a
    folder of at least 2.
  - One confirmation on the device that made the deletes is carried in their tombstones, so other devices apply them
    into their trash without asking again.
  - A renamed folder is a move, not a delete.
- **D2. Deletes are recoverable.**
  - A delete on this device moves the file into `<root>/.azlin/sync/trash/<date>/`, on the root's own filesystem, so it
    is a rename.
  - The space keeps tombstones and versions for 90 days, and they do not count towards the quota (their size is shown as
    its own line).
  - A share participant's delete lands in the owner's trash and versions too.
- **D3. The root's identity.**
  - At pairing the engine writes `<root>/.azlin/sync/root-id`.
  - A pass whose root is missing, is not a folder, or lacks that marker changes nothing anywhere and says so.
  - A root plugged in again (a new device id) is recognised by the marker.
  - Disks mounted inside the root are never walked into.
- **D4. A loop detector.**
  - If a file's state returns to one it had within the hour, three times (deleted and restored, version A, B, A), the
    file is frozen and the user is asked.
  - A file that grows (a log) never repeats a state, so it never trips the detector.
- **D5. No login path removes a file.**
  - Logout, unpairing, uninstall, re-login, lost or corrupted state, and moving the root never delete anything.
  - At a fresh pairing, a local file the drive deleted meanwhile is kept and listed, and is not sent again until the
    user chooses (this fixes F8).
- **D6. An incomplete read is never a deletion.** The following are all unknown and never deleted, and nothing below
  such an item is deleted until a complete, clean read:
  - a file or folder that cannot be opened;
  - a remote entry that cannot be read (it fails to decrypt, it names no content);
  - a corrupt repository;
  - a file still settling;
  - whatever a link or a mounted disk now hides where a synced folder was;
  - a file an app is saving (its old bytes sit for a moment in an ignored temp file of the same folder);
  - anything while the repository has unknown format features.
- **D7. Every destructive step is logged** in the device's operations log: a move into the trash, an overwrite, a
  conflict rename, a move.

#### Names, files and filesystems

A remote name is untrusted input from another device, another system or another person. The name policy is the same on
every client:
- Names fold to NFC (and case-fold[^case-folding] on disks that ignore case) for comparison.
- The original bytes are kept.
- Nothing is ever renamed silently.

- **P1. Case collisions:** two drive names that one disk takes for the same name (`Report.txt` and `report.txt` on
  APFS[^apfs] or NTFS[^ntfs]).
  - The one already here, otherwise the one committed first, comes down; the other is listed and stays on the drive.
  - Nothing is overwritten.
  - A case-only rename is a rename on both sides.
- **P2. NFC and NFD:** the original bytes are stored and names are compared in NFC. A local NFD name and the drive's NFC
  name are one file, and ignore rules match in NFC.
- **P3. Windows reserved names** (CON, aux, `nul.tar.gz`, COM¹), trailing dots and spaces, and paths past
  MAX_PATH[^max-path] are valid on other systems and flagged on Windows.
- **P4. Forbidden characters per system and per disk.**
  - Refused everywhere: NUL, controls (C0, DEL, C1), backslash, noncharacters, invalid UTF-8.
  - Refused on Windows: `<>:"\|?*`.
  - Each root is probed for what its filesystem refuses (Linux's vfat[^fat32] and exfat[^exfat] refuse `?` and `:` and
    strip trailing dots; macOS's drivers map them).
- **P5. A name valid here and not elsewhere** is synced here and listed for the system that cannot hold it. On that
  system it stays on the drive and is listed. A rename into such a name keeps the old copy there.
- **P6. Mode bits and attributes.**
  - The user's executable bit syncs as part of the file.
  - Group and other bits and setuid/setgid/sticky[^setuid] never come from a remote entry: at most `rwxr-xr-x`.
  - Modification times travel and are set on downloads.
  - Extended attributes, resource forks and flags[^xattr] are not synced, and the folder's status says so once.
- **P7. 0-byte files** are real files, and a file truncated to 0 bytes syncs as 0 bytes. A failed download never leaves
  a 0-byte file. Sparse files[^sparse-file] arrive byte for byte. Empty folders are repository entries.
- **P8. Huge files** stream in parts both ways, are never held in memory, and resume. A file too big for the target
  filesystem (FAT32's 4 GiB - 1) is listed, never truncated.
- **P9. Locked files** (Word, a database) are retried with backoff[^jittered-backoff] and listed. The rest of the pass
  goes on.
- **P10. Atomic saves are one change:** write-temp-then-rename, Word's rename dance, editors' backups and swap files all
  count as one change. A pass in the middle of a save deletes nothing (D6), and no conflict copy ever lands inside
  `.git`.
- **P11. Ignored files** never go up or come down: the systems' bookkeeping (`.DS_Store`, `Thumbs.db`, `desktop.ini`,
  `._*`, `.Trashes`, `$RECYCLE.BIN`, `lost+found`, `.Trash-*`), temp and lock files, `.git/`. Plus the folder's own
  ignore file, which syncs. Excluding or including again deletes nothing.
- **P12. Time is a hint, never the decision.**
  - The cache key includes ctime, which no tool can set back, so `touch -r` and `rsync -t` edits are seen.
  - Times from 1970 to 2100 and future times are accepted.
  - A touch alone sends nothing.
- **P13. On-demand files** (macOS File Provider[^file-provider], Windows Cloud Files[^cloud-files], FUSE[^fuse] on
  Linux; a second local backend, below):
  - bytes are dropped only after the drive acknowledged them with a matching hash;
  - eviction by the operating system (OS) never loses a version;
  - toggling the mode deletes nothing.
- **P14. FAT32 and exFAT** (USB sticks, SD cards): 2-second times and unstable inode numbers cause no churn, and their
  name and size limits are probed and listed.

#### Failures

- **E1. Offline edits** (edits, deletes, moves) merge on reconnect under C1 and C2.
- **E2. Sleep and resume:** a pass frozen for any time re-checks every file before it writes, and a full rescan follows
  the wake.
- **E3. Disk full.**
  - A download that cannot fit, keeping a reserve free (default 1 GiB, a setting), is not started.
  - A download that hits ENOSPC[^enospc] anyway leaves the old version whole and no temp file.
  - Other files go on.
- **E4. Quota exceeded** (`quota_exceeded`) is handled per file: the file is listed and the local file is untouched. The
  files that fit go up.
- **E5. Network loss mid-transfer.** Parts resume, and the repository never names a pack that is not stored.
- **E6. Per-file retry, never a global stall.**
  - Server failures are retried with exponential backoff, jitter and a ceiling.
  - `retry_after` and `overloaded` (with its alternatives) are honoured, never asked early.
  - A file that keeps failing is listed every pass while the others go on.
  - Revoked credentials (`revoked`) say "sign in again" and keep the edits.
- **E7. Many small files** are packed into 4 MiB packs (AZP2), with many operations in flight and one commit per batch.
  - The measurement is 20,000 files of a few KiB, up and down, in one sitting: under 10 minutes (est.) to the stage-0
    server over 100 Mbit/s.
  - Nothing is sent again on the next pass.
- **E8. kill -9 at any moment**[^kill-9] converges in the next pass: no temp file left, no doubled conflict copy,
  nothing lost.

#### Other devices and other people

- **M1. Other devices and share participants are untrusted input.**
  - Every remote entry is checked before it touches the disk: its structure, its name, its kind (links), its size, its
    path through local links.
  - A bad entry is listed and frozen, never "deleted" (D6).
- **M2. The server is untrusted too** (end-to-end encryption).
  - Every byte is checked against its hash and its authenticated encryption[^aead], pointers against their author's
    signature, and the head never goes back (S15).
  - Responses are keyed by account and a foreign one is dropped.

#### Encryption, packing, compression

- **I1. Content is AZL2** (5.7).
  - Files are cut into content-defined chunks[^content-defined-chunking], sealed[^sealed-object] under keys derived from
    the space's `K_chunk`, and packed into AZP2 packs (a pack is rewritten, never edited).
  - The repository's pointer names the file version, its chunks and its plaintext BLAKE3[^blake3].
  - A batch from one pass fills packs of its own.
  - Keys for shared spaces travel as wraps[^key-wrap] in the same commit as the files.
  - Deduplication[^deduplication] happens only within one space, never across spaces, accounts or a purge.
- **I2. Compression (azlin-compress).**
  - The decoder's `max_decoded_len` is the file's declared size from its sealed pointer.
  - The declared size is checked against the local disk (E3) before any download.
  - A stream that would grow past it is stopped, nothing is written and the file is listed.

#### What the user sees

- **O1. A per-file problem list, no silent skips.**
  - Every skipped, refused, held, frozen or failing file is listed with a code and a reason, and stays listed until it
    is resolved.
  - The problems covered are: links, special files, names, collisions, unreadable files, settling files, quota, disk,
    locks, loops, held deletes, sign-in, updates.
  - "Up to date" means nothing is pending and nothing was skipped.
  - Names are shown escaped (S12).

#### Security

**Resolving paths.**

- On POSIX[^posix], the engine walks every path from an open descriptor[^file-descriptor] of the root, one segment at a
  time, and opens each segment with `O_NOFOLLOW`[^o-nofollow].
- Every create, rename and delete names its file relative to its folder's descriptor (`openat`, `mkdirat`, `renameat`,
  `unlinkat`)[^openat].
- On Linux 5.6+, `openat2` with `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_XDEV` does the whole walk in the
  kernel. On macOS 11+, `O_NOFOLLOW_ANY` refuses a link anywhere in the path.
- On Windows, the engine opens handles relative to the folder's handle with `NtCreateFile`, `FILE_OPEN_REPARSE_POINT`
  and `OBJ_DONT_REPARSE`, and refuses reparse points[^reparse-point].
- The engine opens regular files with `O_NONBLOCK`, then runs `fstat` on them and checks that each is the inode the scan
  saw.

- **S1. Links in the root are inert.**
  - They are never followed when scanning or reading.
  - With the strict default they are listed and skipped.
  - A pairing may sync relative links whose target stays inside the root as link objects.
  - A synced folder replaced by a link keeps its drive copy (D6).
  - A link loop ends the scan.
- **S2. Nothing is ever written through a link,** whether a remote device made it or the user did.
  - A remote link pointing out of the root (`../../`, absolute, `/etc`) is never created.
  - A remote file under a local link (F1) is refused and listed.
- **S3. TOCTOU (time of check to time of use).**[^toctou]
  - A folder swapped for a link between the scan and the write makes the descriptor walk fail, never redirect.
  - A file swapped for a link or a FIFO before its upload is refused by `O_NOFOLLOW`, `O_NONBLOCK` and the inode check.
  - The target is checked again right before the rename.
- **S4. Hard links:**[^hard-link] a download replaces the name by rename and never writes into the shared inode, so a
  hard link of a file outside the root never carries a remote write out. Hard links inside the root sync as independent
  files.
- **S5. Windows junctions and reparse points** count as links (S1, S2).
- **S6. macOS aliases** are small files and sync as such; their target is never resolved.
- **S7. Mount points and bind mounts inside the root**[^bind-mount] are never walked into (another `st_dev`, or on Linux
  a mount-table entry, since bind mounts share `st_dev`). Unmounting one deletes nothing.
- **S8. Traversal in remote names** is refused before any path is built. The refused forms are: `..`, `.`, empty
  segments, absolute paths, UNC (Universal Naming Convention) paths[^unc-path], drive letters and drive-relative names
  (`C:x`, `dir/C:x` on Windows), backslashes, NUL, controls, overlong or invalid UTF-8, and alternate data streams
  (`file:stream`) on Windows. The policy runs on the whole key and on each segment.
- **S9. FIFOs, sockets and device files** are listed and never opened, so a pass cannot block forever.
- **S10. No setuid, setgid, sticky or group/other write bits from a remote entry;** at most the executable bit.
- **S11. A case or normalization collision is an attack vector:** a participant's `Report.pdf` or decomposed
  `résumé.pdf` never overwrites the victim's file. Two layers stop it, the name fold (P1) and the re-check before the
  rename (A5).
- **S12. Confusable names** are flagged and always shown escaped (`invoice<U+202E>fdp.exe`). They are: a right-to-left
  override[^bidi-override] that turns `.exe` into `.pdf`, invisible characters, mixed scripts, and look-alike dots and
  slashes.
- **S13. Decompression bombs**[^decompression-bomb] stop at the declared size (I2).
- **S14. Quota exhaustion through shares.**
  - A participant's writes count against the participant's own quota, with a per-share cap set by the owner (the grant's
    `payer` and `cap_bytes`, 5.4).
  - On the client, downloads keep the disk reserve (E3), so another person's files never fill the victim's disk, and the
    victim's own work still syncs.
- **S15. A malicious server.**
  - Bytes that do not match the hash and short bodies are refused and the old version stays.
  - A space head older than the last one seen is refused, unless a restore that the operator announced with the map key
    raised the restore epoch and names the entry that the head points to (V3).
- **S16. Ignore-file changes by others are shown:** files that stop syncing because someone changed the shared ignore
  file are listed, never quietly left behind.
- **S17. The engine's own bookkeeping** (`.azlin/` at the root: the marker, the trash) cannot be named by a remote key,
  so the root marker cannot be overwritten.
- **S18. Quarantine for other people's files.** These files get `com.apple.quarantine` on macOS or Mark of the
  Web[^mark-of-the-web] on Windows, so Gatekeeper[^gatekeeper] and SmartScreen[^smartscreen] check them before they run:
  - a file from a share participant;
  - a program, script or macro document changed by a device that is not the user's own;
  - every unverified version (6.12).
- **S19. Local secrets.**
  - The state folder is 0700 and its files 0600 (they name every file).
  - Keys live in the OS keyring[^keyring], never in argv[^argv] or logs.
  - File names never go into crash reports.

#### The storage side

The sync's guarantees end at the store's. These rules belong to the storage layer; the harness's server scenarios check
them from the client's side.

- **V1. A node lost during an upload loses nothing acknowledged** (saved means k + 1 fsynced shards[^erasure-coding],
  2.12); the client retries until its commit lands.
- **V2. A partition[^network-partition] between datacenters** (2.10) makes writes wait and retry; the client never sees
  a delete.
- **V3. A restore from the off-site copy is announced** (a record with the next restore epoch, which the metadata group
  writes and the operator signs with the map key, 2.17) and heals from the clients.
  - Files committed during the copy's lag are sent again by the devices that hold them, never deleted.
  - An unannounced older head is still refused (S15).
- **V4. A restore onto a replacement** (`azctl server approve --replaces`, the restore drill), point-in-time
  restores[^point-in-time-restore] and moves between clusters keep trash, versions and every committed file; the clients
  converge without deletes.
- **V5. A corrupt shard or pack is found and healed** (scrub[^scrub], BLAKE3 on every read); the client never gets wrong
  bytes, and object churn causes no spurious errors.
- **V6. The off-site copy is audited.** A periodic read-back of a sample plus a listing diff finds a gap before any
  restore needs it (F11).
- **V7. An active user's data is never deleted by policy.**
  - Quota overage, expiry, failed payments, smaller plans, inactivity and abuse flags lead to read-only, with numbered
    notices, an audit log and a human review before any deletion.
  - An unpaid account past its read-only time is locked and its data moved (never deleted) to offline storage after a
    verified export, with its registry segment, kept up to ten years as the terms say at signup (5.17).
  - Its proven owner who pays three months gets it back.

#### The competitors' 15 lessons, mapped to the rules

Each of the 15 lessons is mapped to the rules that answer it. Lesson 1 is that an incomplete read is never a deletion
(rules D6, D3, A6). Lesson 11 is that symlinks are inert and every path is contained (S1-S3, S7, S8). Lesson 15 is that
mobile upload is resumable, idempotent[^idempotent] and loud (E8, O1). (full table: tables.md, 6.10 lessons)

#### Go-live items

- **The client never deletes as a side effect; a loop detector stops and asks.** D1-D7: every delete needs a complete
  read and passes one breaker; trash and versions come first; every destructive step is logged; A-B-A loops freeze.
- **No logout, uninstall or re-login path removes local files.** D5: unpairing forgets the state only. A re-pair agrees
  by hash and never deletes; a file deleted elsewhere meanwhile is kept and asked about.
- **Many small files must not collapse; measure 20,000.** E7 and I1: packing with one commit per batch;
  `res-many-small-files-20k` with `--adapter engine` is the check.
- **Versioning and trash from day one, their size shown apart from the quota.** D2: local trash plus 90 days of
  versions, outside the quota, shown as their own line.
- **Linux client and command line at launch, not beta.** One library: `azcloud sync` and AzDrive call it, and the
  virtual machine (VM)[^virtual-machine] matrix runs every scenario on all the filesystems listed under The harness.

#### The harness

`sync-chaos/run.sh` takes these options:
- `--selftest` runs every scenario against the reference engine (a Python oracle[^test-oracle], one pass at a time) and
  against the mutants, which must all fail.
- `--vm linux` runs the scenarios in a Linux guest on ext4[^ext4], xfs[^xfs], btrfs[^btrfs], FAT32, exFAT and
  case-folding ext4 (plus `vm/power-cut.sh`).
- `--adapter azcloud` or `--adapter engine` runs the scenarios against the real engine.
- `--dc` runs the storage-side scenarios against a local cluster.
- `--coverage` checks that every catalogue entry is named by a scenario.

The reference proves the scenarios, not the engine's speed, so E7's bar stays an estimate until the engine runs it.

**Windows runs like the others** (v1):
- every scenario runs on the Windows runners of continuous integration (CI)[^continuous-integration] (NTFS);
- a local Windows guest is built once by an unattended install (`autounattend.xml`[^autounattend] accepts the licence,
  with the owner's licence key), and every run starts from its snapshot;
- so F7, the Windows rules and the Cloud Files placeholders are checked on every run, as macOS and Linux are.

#### Build order

1. **Harden today's engine before launch** (azul). Fix F1-F10 in azcloud-kit and azul-storage:
   - descriptor-relative I/O (S1-S3);
   - the root marker (D3);
   - the trash (D2);
   - fsync (A5);
   - the name policy with per-volume probing (P1-P5, S8, S17);
   - the rollback check and the restore epoch (S15, V3);
   - the re-login rule (D5);
   - the breaker for small folders (D1);
   - save detection and the settle period (D6, A6);
   - the mode-bit rule (S10);
   - the disk reserve (E3).

   Acceptance: `run.sh --host --adapter azcloud` green except the scenarios that need harness faults.
2. **The engine** (azul): the watcher with full rescans and `watch` (A2), the journal (A4), the loop detector (D4), the
   operations log (D7), the per-file problem list in AzDrive (O1), quarantine marks (S18), bounded retries (E6); then a
   command line the `engine` adapter drives, so every scenario runs against it.
3. **Storage side** (iso): restore announcements (V3), the copy audit (V6), the account policy test (V7), share quotas
   (S14).
4. **Then**: folder identity for composed renames (`merge-rename-compose`, including folder case renames), empty folders
   as entries, one-way pairs, a verify pass against local bit rot, then on-demand files (P13: macOS File Provider,
   Windows Cloud Files, FUSE on Linux) and the mobile upload queue.

All four steps are v1: macOS, Linux and Windows, on-demand files and the mobile upload queue included. Nothing is
deferred to a later redesign. Each step adds its scenarios to the harness before it is built; on-demand files get their
own (hydration[^hydration] that fails halfway, eviction of a file not yet uploaded, a placeholder renamed while
offline).

**On-demand files are a second local backend.**
- macOS File Provider puts the sync root into `~/Library/CloudStorage`, which the system owns, and calls the app's
  extension for every change. An external drive cannot be the root.
- Windows Cloud Files works through its own callbacks.
- Most of the local half described above (the scan, the watcher, the root marker) does not apply to these two, so File
  Provider and Cloud Files are a backend of their own with their own scenario set.
- Linux gets on-demand files through FUSE.
- Normal folder sync stays on all three systems.

**Phones in the background.** iOS transfers in the background only through background
URLSession[^background-urlsession], which speaks HTTP(S) only. So `azlin/1` uploads run in these cases:
- while the app is open;
- in "Back up now", a session the user starts, which iOS continues in the background (a continued-processing
  task[^continued-processing-task]);
- overnight while the phone charges (background processing tasks[^background-processing-task]);
- on Android as user-initiated data-transfer jobs (data-sync foreground services[^foreground-service] are capped at 6
  hours a day since Android 15).

The app tells the user these limits. Its extensions[^app-extension] (notifications, File Provider, share) use their own
sub-keys (5.3), and their memory is measured, because extensions are limited to about 24 MB (check).

### 6.11 `drive.azlin.io`: AzDrive in the browser

AzDrive itself is built for the browser with azul's WebAssembly (wasm)[^webassembly] target, so `drive.azlin.io` runs
the same code as the desktop and phone apps and decrypts in the browser. It is built once azul's wasm support lands
(A14).

- **App names.** Every app gets a name under `azlin.io`: `drive.azlin.io`, `mail.azlin.io`, `calendar.azlin.io`,
  `contacts.azlin.io`, `meet.azlin.io`, and `docs.azlin.io` for documents, spreadsheets and slides. They are subdomains
  of `azlin.io`, never a separate domain. Each serves the same app built for wasm, and all share the bridge described
  below. A white-label workspace uses the same names under its own domain (8.7).
- **Google Workspace products and their Azlin names** (the apps are in azul's `examples/`):
  - **Gmail**: `mail.azlin.io`; app azul-mail.
  - **Calendar**: `calendar.azlin.io`; app azul-calendar.
  - **Drive**: `drive.azlin.io`; app azul-drive.
  - **Docs, Sheets, Slides**: `docs.azlin.io`; apps azul-writer, azul-sheets, azul-show.
  - **Meet, Chat**: `meet.azlin.io`; app azul-meet (AzChat is the same code, 6.5).
  - **Contacts**: `contacts.azlin.io`; app azul-contacts.
  - **Keep, Tasks**: `notes.azlin.io`, `tasks.azlin.io`; apps azul-notes, azul-tasks.
  - **Forms, Sites**: ShareDot pages (6.13), a template each.
  - **Vids**: no Azlin name is listed; app azul-videocut.
  - **Cloud Search, assistant**: no Azlin name is listed; azul-search, on-device intelligence (6.7).
  - **Password manager**: `passwords.azlin.io`; app azul-password-manager.
  - **Admin console, Groups, Vault**: AzWorkspace (8): groups, retention, holds, the compliance journal.
  - **Photos**: AzDrive's photo view: a folder with many photos is detected and shown as a timeline; app azul-drive.
- **Server.** The server runs on Fly.io[^fly-io]. It serves the wasm files and the first HTML page with its small
  scripts, and it is the bridge for what a browser cannot do. azul's wasm build turns the app's socket calls into a
  WebSocket[^websocket] to this server.
- **Storage traffic.** For storage the bridge forwards packets only (3.7):
  - The QUIC[^quic] stack (noq)[^noq] runs inside the wasm and builds every packet itself, the gate's tag included.
  - The bridge sends those packets over the User Datagram Protocol (UDP)[^udp] to nodes of signed maps, and sends the
    answers back.
  - The bridge never terminates QUIC, sees only sealed packets, keeps no addresses on disk (R1), and reaches nothing
    else, so it is not an open proxy.
- **Only the platform layer differs from the desktop.** Desktop and phone compared with the browser:
  - **Network**: desktop and phone use UDP sockets; the browser uses the WebSocket bridge.
  - **Keys**: desktop and phone use the operating system's keychain[^keychain] (Secure Enclave[^secure-enclave], Trusted
    Platform Module (TPM)[^tpm]); the browser uses a passkey[^passkey] (see below).
  - **Local state**: desktop and phone use files; the browser uses the origin's private file system (OPFS)[^opfs] and
    IndexedDB[^indexeddb].
  - **Folders**: on desktop and phone any folder syncs. In the browser, a folder the user picks syncs where the browser
    allows it (the File System Access API[^file-system-access-api] in Chromium). Elsewhere the user can browse, preview,
    upload and download.
  - **Crypto**: desktop and phone use native code with single instruction, multiple data (SIMD)[^simd] instructions; the
    browser uses wasm SIMD in a Web Worker[^web-worker].
- **Sign-in is a QR scan.** `drive.azlin.io` or `mail.azlin.io` shows a QR code. The phone or desktop app scans it and
  compares the fingerprint phrase. The browser is then enrolled as a device of its own, with its own device key,
  approved by the scanning device. The paper code also works (7.5), with its wait.
- **New users can start in the browser.** With no app and no account, the page creates a new identity:
  - The device key and member key are made in the browser, and the page cannot read out the half that WebCrypto makes
    (below).
  - The user buys storage in the same page, through the payment provider's checkout.
  - Saving the recovery key is required at signup (the paper key PDF, 7.4), because clearing the browser's site data
    deletes its keys. The page then suggests the app or a second device.
- **Keys: a passkey replaces the keychain.** A web page cannot read the system keychain, but a passkey gives it what it
  needs:
  - The browser is a device like any other, with a device key of its own.
  - Each of our keys has two halves (5.5), and the two lie differently:
    - The **Ed25519 and X25519 halves**[^ed25519][^x25519] are made by WebCrypto[^webcrypto] as non-extractable
      keys[^non-extractable-key]: the page can use them and never see them.
    - The **ML-DSA and ML-KEM halves** exist in no WebCrypto that we can count on yet. They lie in IndexedDB, sealed
      under an AES key of WebCrypto that is non-extractable too, and under the secret of the passkey where the browser
      gives one (next point).
    - A signature needs both halves. So a script that copies everything the page can read signs nothing on another
      computer. While the page is open it can still let the browser sign.
    - A browser whose WebCrypto has no Ed25519 or X25519 keeps those halves sealed like the others, and the page says
      that it protects less.
  - The sealed halves are unwrapped[^key-wrap] with the PRF (pseudo-random function)[^webauthn-prf] **output of a
    passkey**: WebAuthn's[^webauthn] PRF extension gives the page a stable 32-byte secret each time the user verifies
    (Face ID, Touch ID, Windows Hello, a security key). The passkey's private key never leaves the authenticator, and
    the secret lives only in memory while the tab is open.
  - Where a browser lacks PRF, only the non-extractable AES key protects the sealed halves. It is bound to that browser
    profile, without a biometric.
  - On later visits the passkey only unlocks the key this browser already holds. It never enrolls a browser, so a
    passkey that syncs (iCloud Keychain, Google Password Manager) gives whoever controls that account no new device. A
    business policy may forbid browser devices altogether (`browser_devices`, 5.10).
  - Support: PRF with platform passkeys is available in current Chrome and Safari 18+; Firefox and Windows Hello vary
    (check per platform).
  - Signing out deletes the wrapped key, and a lost browser is revoked like any device.
- **Links** open here without the app. `anyone` and `password` links need no account; named audiences sign in (5.12).
  The page shows that one file or folder exactly as the desktop app does. Video and audio play while they download
  (Media Source Extensions[^media-source-extensions], 5.12). Right-click "Report..." works as in the apps (3.9).
- **No active content.** Shared HTML, SVG and the scripts in PDFs are never rendered as active content, here or in the
  apps.
- **Post-quantum[^post-quantum] TLS.** Transport Layer Security (TLS)[^tls] inside the wasm uses the pure-Rust
  ML-KEM[^ml-kem] provider (5.5), checked by the per-target test.
- **Trusting the page.** Whatever code the server sends sees the keys while the page is open, so a compromised
  `drive.azlin.io` could leak them; native apps do not have this weakness. Hence:
  - The wasm bundle and the page are built reproducibly[^reproducible-build], with their hashes in the signed release
    manifest.
  - The bundle goes live only after the phone approval and is in the transparency log[^transparency-log] (2.19, 2.20).
  - They are served with Subresource Integrity[^subresource-integrity], a strict
    Content-Security-Policy[^content-security-policy] (no inline script, no other origin, `connect-src` only the
    bridge), `immutable` caching[^immutable-caching], no cookies and no analytics.
  - The page shows its version and hash, which the desktop app can compare with the release.
  - `app_only` keeps a sensitive link out of browsers. (A business policy can also forbid browser devices, see Keys
    above.)

### 6.12 Footholds: attacks on users that leave the encryption alone

The protocol is a hard target, so an attacker looks for a foothold instead: code running on a user's device, a user's
trust, or an asset beside the data (the domain, the updates, the operator's Mac). The defences run on the devices;
nothing here sends content anywhere.

**Other people's bytes**:
- **Azlin's own decoders** (images, PDF, Office, archives, `azlin-compress`, Lepton[^lepton] and preflate[^preflate])
  are written in Rust and run in the app. They keep hard limits: the decoded size from the sealed pointer (I2), a time
  and memory budget, and no panics[^rust-panic] on bad input (the decoder crates deny `unwrap`, `todo` and slice
  indexing).
- **A decoder that links C or C++ code** runs in a child process with no keys and no network, and hands back pixels or
  text only.
- **Video and audio use the operating system's decoders**: VideoToolbox[^videotoolbox] and AVFoundation[^avfoundation],
  Media Foundation[^media-foundation], MediaCodec[^mediacodec]. On Linux, the distribution's libraries
  (GStreamer[^gstreamer], FFmpeg[^ffmpeg]) run in the app's own process and are kept current by the distribution (check
  whether to isolate them).
- **Mail.** MIME[^mime] (Multipurpose Internet Mail Extensions), HTML and attachments go through the same decoders.
  AzMail never joins a decrypted part with the unencrypted HTML around it and never loads remote content into an
  encrypted message (the EFAIL[^efail] attacks). Each encrypted part renders on its own, marked as encrypted. Links in
  mail are inert until clicked, with their real target shown.

**Remote images in mail, without telling the sender who reads when**: the customer's mail ingress[^mail-ingress] fetches
a message's remote images when the message arrives and seals them into the drop beside the message. It fetches over
HTTPS only, from public addresses only, with no redirects into private ranges, at most 20 images and 10 MB per message
(est.). AzMail then shows the images from the drop and never contacts the sender's servers, so a tracking
pixel[^tracking-pixel] learns only "delivered". This is the default for workspaces with an ingress. For an Internet
Message Access Protocol (IMAP)[^imap] account in AzMail, images stay off, with "load images from this sender".

**AzMail's bridge** is part of AzMail on the desktop: one app. AzMail runs a local service, so Thunderbird, Apple Mail
or Outlook connect to it as to any mail server (IMAP, Simple Mail Transfer Protocol (SMTP)[^smtp] submission, Post
Office Protocol version 3 (POP3)[^pop3], CalDAV[^caldav], CardDAV[^carddav]). It decrypts the mail space for them and
encrypts on send, with the automatic OpenPGP[^openpgp] and S/MIME[^smime] of 6.3.
- It listens on 127.0.0.1 only, and every mail program gets its own generated password, shown and revoked in AzMail.
- Its HTTP services (CalDAV, CardDAV) accept only the Host names `localhost` and `127.0.0.1` and send no Cross-Origin
  Resource Sharing (CORS)[^cors] headers, so a web page cannot reach it, not even by DNS rebinding[^dns-rebinding].
- It runs on the desktop only: phones run no background services.

**Content placed with a stolen key** gets a minimal protection on the device. Every file version's pointer names the
device that wrote it (5.7), and that device has signed the entry of the space's log that brought the version (5.9). The
app opens that entry and checks both, and that the device had the right to write there.
- A version that no entry brought shows a red banner, never opens or runs on a double-click, and is listed in the
  space's activity as an unverified change. The same goes for a version whose entry was signed by another device, by an
  unknown one or by one that may not write any more.
- When the entry cannot be fetched now, for example without a connection, the app says that the author is not known yet.
  It shows no banner then, and no name either.
- A program, script or macro document changed by a device that is not one of the user's own gets the quarantine
  mark[^quarantine-mark] (S18), even inside the user's own spaces.

**Phishing in shared files and mail** gets a warning, checked on the device. Before showing a file, link or mail from
outside the workspace, AzDrive and AzMail look for:
- login forms in HTML or PDF;
- look-alike domains in links (confusable characters[^confusable-characters], punycode[^punycode], a list of common
  brands and the workspace's own domains);
- links whose text and target differ;
- urgent-payment wording.

A hit shows a banner above the preview ("This file asks for a password. Azlin never does. It comes from Anna Kowalski,
outside your workspace."), and every link shows its real target before it opens. The check runs locally, never blocks
and never reports anything.

**A collaborator who is not what they seem** (fake job interviews that get people to run a script):
- A folder shared by someone outside the user's workspace, or by a contact first seen in the last 30 days (est.),
  carries a banner in AzDrive and in its command bar: "Shared by Ben Ortiz 2 days ago. Running code from it runs it as
  you."
- Before AzDrive runs anything in such a folder (a double-click, the command bar), it names what will run and points out
  the places that run code by themselves: install scripts (`package.json` scripts, `setup.py`, build scripts), editor
  tasks that run when a folder opens (`.vscode/tasks.json` with `runOn: folderOpen`[^vscode-tasks]),
  `.git/hooks`[^git-hooks].
- `.git/hooks` and folder-open tasks from others arrive inactive (hooks without the executable bit[^executable-bit],
  tasks renamed with `.inactive`) until the user accepts them once. AzDrive's git bar runs no hooks.

**Double-click to run, with a prompt**: the executable bit travels with the file (S10).
- Running a file from AzDrive asks once per file version: "Run deploy.sh? Ben Ortiz changed it yesterday. It can do
  anything you can." Files from the user's own devices run without asking, unless the version is unverified.
- The operating system's own check (Gatekeeper[^gatekeeper], SmartScreen[^smartscreen]) still applies to other people's
  files (S18). Linux has none, so AzDrive's prompt is the check there.

**Invites, links and workspaces**:
- The join screen shows the workspace's verified domain (its `_azlin` record and pin, 8.4) and warns on a workspace the
  user has never joined.
- App links and `azlin://` strings never connect, join, import or accept anything without a confirmation screen naming
  who is behind them.

**Messages and notifications**:
- There are no automatic link previews.
- A message from someone outside the workspace arrives as a request and notifies nobody until the user has replied once.
- The sender's name leads every notification.

**The customer's domain**: the Cloudflare[^cloudflare] token on admin devices opens only with a biometric. AzWorkspace
compares the zone[^dns-zone] with what it wrote at every run and alerts on any change it did not make, MX[^mx-record],
NS[^nameserver] and SPF[^spf] above all, because a changed MX record intercepts every password reset the company
receives.

**The operator's Mac**: AzCtl treats what it reads from `fleet`, `tele`, `bulk`, provider APIs and scanned QR codes as
hostile input: strict schemas, size limits, fuzzed parsers[^fuzzing], plain text only. Every signing prompt shows
exactly what is signed.

**Updates**: see 2.20, "If the owner or `azlin.io` is compromised".

### 6.13 ShareDot pages: small apps inside a space

A ShareDot page is a zip of wasm[^webassembly] and files that lives in a space. It is made from a template with "New ->
ShareDot page" in AzDrive. Examples are a form that writes its answers into a table, a wiki, a small database app and a
WordPress[^wordpress] site. Its code runs on the users' own devices; storage is the only server. It is mostly for inside
a company; publishing to the internet comes after.

**Where a page runs**:
- **Desktop AzDrive**: in the Wasmer[^wasmer] sandbox (WASIX[^wasix]). A page sees only its own folder and its own log.
  It has no network and no other files unless an admin of the space grants one (a network allow-list, sending mail
  through the workspace's relay[^sending-relay]).
- **The browser** (`drive.azlin.io`): in an iframe[^iframe-sandbox] with no origin of its own
  (`sandbox="allow-scripts"`, never `allow-same-origin`) and a strict Content-Security-Policy[^content-security-policy],
  so it cannot reach AzDrive's keys or storage. It talks to AzDrive through messages only, and AzDrive applies the
  page's grants.
- **iPhone and iPad**: Apple forbids apps to download and run code that changes what the app does (App Store guideline
  2.5.2), but allows HTML5 and JavaScript mini apps (4.7, with reporting, blocking and an index of the mini apps). So on
  iOS a page runs in WebKit's[^webkit] web view[^webview] with WebKit's own wasm, never in a runtime of Azlin's own.
  azul's own HTML rendering is unaffected, because it runs no downloaded code
  ([guidelines](https://developer.apple.com/app-store/review/guidelines/)).
- **Android**: in the app's wasm runtime, which counts as a sandboxed interpreter (check against Google Play's policy on
  downloaded code).
- Code from colleagues therefore always runs sandboxed. Only native scripts and programs go through the run prompt
  (6.12).

**Data, with several editors**:
- **The page's own table.** Every write is one record in the page's ordered log (`log_append`, 5.13), sequenced by the
  metadata group. Each device replays the records in order into a SQLite[^sqlite] file, so every device holds the same
  table. Time and random values come from the record, so the replay is the same everywhere.
- **Files.** The page's folder is versioned and committed like any file (6.10).
- **Who may read and write.** The space's grants decide (5.4). There is no password inside a page.
- **Answers from outside the company** (a public form) use a file request (5.12). Answers arrive as sealed drops, and a
  member's device adopts them into the page's log.

**Secrets, for pages that talk to the company's own systems**:
- A secret (a database password, an API key) never travels to the people using a page: whatever runs on their device can
  be read there.
- So a page can name a **host**: one company device (a desktop running AzDrive, or the key agent's machine) that holds
  the secret, sealed to that device's key in its keychain[^keychain], and runs the page's host part in the sandbox.
- Users' devices write requests as records in the page's log. The host carries them out against the company's system and
  writes the results back as records. When the host is off, requests wait in the log.
- Template authors mark the host part. AzDrive never syncs it, or its secrets, to other devices.

**Templates**:
- A **Form** has a schema, its answers go into the table, and the public variant goes through a request.
- A **Wiki** keeps pages as files with history.
- A **Table** is a small database app with views.
- A **Blog** template also exists.
- The **WordPress** template uses PHP built for wasm, with its database in the page's table (check its size and speed).
- Templates are signed releases (2.20) and update through the same checks.

**Publishing to the internet** (later):
- An editor's device renders a static snapshot (HTML, CSS, images), and the company's own domain serves it: its
  short-link service or its white-label front end (8.7), never `azlin.io`. Search engines see plain pages.
- Interactive parts (forms, comments) post into the company's space through file requests.
- The traffic counts against the company's own download budget (3.8) and runs through its own bridge.

---

## 7. Identity, teams and keys (IAM)

### 7.1 Who the user is: AzWorkspace's first question

AzWorkspace asks first which path the user is on:
- **"just me or my family"**: it asks for a domain (optional), mail choice, storage and inviting family. It never asks
  about identity providers[^idp], policies or groups.
- **"I'm setting this up for my business"**: it asks for all of setup, then for the login system, people and groups,
  policies (each with a recommended default) and device approval. It never asks anything technical without a
  plain-language default.
- **"my company already uses Azlin"** (an employee): it asks for the work address (the workspace is found through
  `_azlin.<domain>`, a Domain Name System (DNS)[^dns] name), the company's sign-in and approval of this device. It never
  asks anything about setup.
- **"I'm IT, deploying to many devices"**: it asks which workspace and which settings to lock. It asks nothing on the
  devices: they arrive configured.

### 7.2 The model: RBAC on a group hierarchy

Access follows role-based access control (RBAC)[^rbac] on a hierarchy of groups.
- **Members** are people. Each is either **managed** or **private**. A **managed** member's keys can be recovered by the
  company through escrow[^key-escrow], and managed is the business default. A **private** member (only their own
  devices) is the personal and family default, and a business can allow it by policy. The app shows each person which
  they are.
- **Groups** nest (a department tree). They can be mirrored from the identity provider (IdP)[^idp], as proposals (7.3).
- **A project can have an end day.** From that day on it gives access to its owner and to nobody else. Members, guests
  and admins of the project are out, on the nodes and on the devices, and a new key is due (5.6). What somebody may do
  without the project stays. The day deletes nothing, and a later day gives the access back.
- **Admin roles** are scoped to a group subtree:
  - An **owner** may do everything, billing and owners included.
  - An **admin** may act on members, devices, groups, spaces and policies in its scope.
  - A **group admin** may do the same, limited to one department.
  - A **helpdesk** member may **open** device requests and suspend, and never approves alone.
- **Resource roles** are mapped to mechanisms:
  - A **space** has the roles manager, editor, viewer and uploader. The mechanism is grants.
  - A **mailbox** has the roles owner, delegate (read; send on behalf) and viewer. The mechanism is grants on the mail
    space. "Send on behalf" is enforced by the sending relay[^sending-relay], and the `Sender` header[^sender-header]
    names the assistant.
  - A **calendar** has the roles owner and editor, and free/busy. The mechanism is grants; free/busy is the availability
    space.
  - **Meeting rules** have the roles creator, member and guest. The mechanism is the meet service's own rules, set by
    admins through its admin API with a member assertion.
  - A **conversation** has the roles manager and member. The mechanism is grants on the conversation space.
- **Policies** (5.10) sit on the account or a group. Subgroups inherit them and may tighten them, never loosen them.
- **No full attribute-based access control (ABAC)[^abac] engine.** The identity provider's conditional
  access[^conditional-access] (device compliance, location, risk) decides at sign-in, and its decision is taken instead
  of an engine of Azlin's own.

### 7.3 Connecting the company's identity

Every login system is supported at launch.

The supported identity providers (IdPs)[^idp], how users sign in, and how people and groups reach the identity service:
- **Microsoft Entra ID**[^entra-id]: users sign in by OpenID Connect (OIDC)[^oidc], also by Security Assertion Markup
  Language (SAML)[^saml]. People and groups arrive by System for Cross-domain Identity Management (SCIM)[^scim] push to
  the identity service.
- **Okta**: sign-in by OIDC and SAML; people and groups by SCIM push.
- **Google Workspace**: sign-in by OIDC. People and groups arrive by Directory API pull by the company's sync
  agent[^directory-sync-agent] (read-only service account; `users.watch`; Reports API for groups). Google's SCIM to
  custom apps is a beta with users only.
- **Authentik**[^authentik]: sign-in by OIDC and SAML; people and groups by SCIM push (users, groups, membership).
- **Keycloak**[^keycloak]: sign-in by OIDC and SAML. It has no SCIM push (since 26.8 it only receives), so the sync
  agent pulls through its admin API or Lightweight Directory Access Protocol (LDAP)[^ldap] federation.
- **JumpCloud**[^jumpcloud]: sign-in by OIDC and SAML; people and groups by SCIM push.
- **On-premises Active Directory (AD)[^active-directory] / LDAP**: sign-in goes through the company's IdP. People and
  groups come through the directory sync agent the company runs, reading LDAPS. Azlin never reaches into the company
  network.

**The identity service** is an apps-layer service, **customer-run by default**: a Worker[^cloudflare-worker] or a binary
deployed by AzWorkspace, with its own database (IdP settings, SCIM token hashes, external id -> member id). There is no
`id.azlin.io`, and Azlin learns no directory data.
- **Sign-in.** It checks the IdP's answer and signs a single sign-on (SSO)[^sso] attestation for the device (5.11). The
  IdP's conditional access (multi-factor authentication (MFA), compliance, location) happens at its sign-in. With
  `credential_ttl` 1 h, its decisions take effect within the hour; a removal in the team log takes effect at once.
- **Its authority** is a `delegate` entry in the team log, signed by admins: its key and the exact ops it may sign.
  Allowed: `member_suspend` and pending-member creation. Never a grant, a role or a key wrap.
- **Provisioning**, by IdP event:
  - A **joiner** becomes a **proposal**: a pending member with groups. An admin approves it in AzWorkspace (a
    quorum[^quorum] for sensitive groups).
  - A **mover** becomes a proposal for the group changes. IdP group mirroring **never grants keys on its own**.
  - **Nested groups** of the IdP keep their shape, as proposals.
    - A SCIM group that has a parent in the IdP (`parent_external_id`) becomes a `group_create` proposal, and when the
      parent changes, a `group_move` proposal. A `scim_membership` row of kind `group` is the same fact seen from the
      parent. The proposal names the mapped parent group, or none when the parent is not mapped yet.
    - A person is proposed only for the groups it is a direct member of. Membership above is computed (7.2) and never
      mirrored.
    - The identity service writes no group entry. An admin approves the proposal in AzWorkspace, picks the kind of the
      group (a mirrored group is a department until then), and the approval is the `group_create` or `group_move`
      entry of the team log.
    - A proposal the rules refuse is shown to the admin with the reason, and is never cut silently: a tree deeper
      than 17 levels, a group that would sit in a project, a cycle (the SCIM endpoint refuses a group nested in its
      own descendant), a second everyone group, or a name that a sibling already has. The same list holds the
      other rules of the team log: a team holds no department, the everyone group has no parent, a parent that
      the IdP never sent, two parents for one group, and a group that moves to or from the top level (the team
      log's `group_move` takes a parent). The crate is `azlin-idp-groups`: pure logic, with a test for each reason.
  - For a **leaver**, attestations stop at once; the identity service signs `member_suspend` by delegation; the key
    agent (if any) or the next admin device starts the offboarding (7.11).
- **Secrets.** OIDC client authentication uses `private_key_jwt`[^private-key-jwt] where possible, SCIM tokens are
  stored hashed and rotated, and LDAP and Google credentials stay only on the company's sync agent.
- **Conformance matrix.** Every connector runs against every provider in continuous integration (CI).
  - Recorded fixtures[^recorded-fixtures] cover all of them (the pattern of azctl's providers).
  - Live test tenants[^tenant] run on a schedule: Entra (Microsoft 365 developer tenant), Okta (developer), Google
    Workspace (test domain), JumpCloud (free), Authentik, Keycloak and Zitadel[^zitadel] in containers, Samba
    AD[^samba-ad] and OpenLDAP[^openldap] for the sync agent (tenant availability from memory).
  - Cases: joiner, mover, leaver; nested groups; renames; a re-hired user (same email, new subject); a user in two IdPs
    during a migration; clock skew.

### 7.4 Keys on devices

- Keys live in the operating system's keychain[^keychain] as device-only items, in an Azlin-only keychain service,
  never in iCloud Keychain or Google's password sync. There is no plaintext fallback. On phones they are in the class
  "after first unlock, this device only"[^after-first-unlock], so the app's extensions can use them while the phone is
  locked (5.3). They are wrapped[^key-wrap] by the hardware P-256 binding key[^p-256] (5.5). iOS 26's Secure
  Enclave[^secure-enclave] also holds ML-KEM[^ml-kem] and ML-DSA[^ml-dsa] keys, a later path for the
  post-quantum[^post-quantum] fields.
- **"Syncing keys" always means a wrap to the new device's key, never a copy.**
- A second device is enrolled from the first (QR code and fingerprint phrase) or by a way back (7.5). A browser is
  enrolled the same way (6.11).
- **Connecting devices in AzWorkspace.** Desktop and mobile are one app codebase, so linking is one flow everywhere. The
  new device shows a QR code. An existing device scans it, compares the fingerprint phrase and wraps the member key to
  the new device ("copy the key over"). Desktop to phone and phone to desktop work the same way.
- **The paper key.** At setup, and whenever the paper code changes, AzWorkspace renders a PDF with the code
  (text and QR, with the address of the storage and the account) and opens the system's save-file dialog, so the user
  stores it where they choose (print it, a USB stick). The page says: "Whoever has this paper can take over your account
  in two days. Do not keep it with your laptop." The app never uploads it. For an escrow[^key-escrow] holder the same
  flow saves its recovery kit.

### 7.5 Enrollment and recovery that an attacker cannot use

Business members are managed by default, and nobody else can "recover" an employee: not an attacker, not Azlin, not the
identity provider (IdP)[^idp], not System for Cross-domain Identity Management (SCIM)[^scim], not helpdesk, not one
admin.

**The usual way: the person's own device lets the new one in, at once.** The new device shows a code, the old one reads
it, both show the same six words, and the person confirms on the old one. That device wraps the member key to the new
one.

**Without a device of one's own there is one order, and the higher one wins, always:**

| | Who | Brings a device in |
|---|---|---|
| 1 | **a second owner**; for somebody who is no owner, as many admins as the quorum asks (5.10) | at once with a passkey, without one after 24 hours |
| 2 | **the paper code** | after 48 hours |
| 3 | **two contacts** together | after 14 days |
| 4 | **a single device** of the person | at once, the usual way above |

- **Throwing a device out counts at once**, for everybody in this table. What that device alone had begun ends with it.
- While something waits, all devices of the person hear of it, by notice and by mail. Whoever stands higher can stop it,
  and nobody else.
- A device that was locked comes back like a new one, with new keys.
- An owner or admin counts in this order after 7 days in the role.
- **An admin has no key of the person.** The device that he lets in makes a new member key (`member_rekey`). What only
  the old key opens comes back with another device, with the paper code or through escrow.
- **A new set of ways back** (5.5) is always made by a device of the person, because only her devices have the key that
  it wraps. Who signs beside the device decides the wait: a second owner or admin none, the paper code 48 hours, two
  contacts 14 days, and a single device alone 30 days. Whoever has only lost the paper loses nothing by the 30 days,
  because the old ways go on. A device that came in by the paper or the contacts has waited already, and one that an
  admin let in does not wait when no device was left that had the person's key.
- **A way back signs in like a device,** with its own key over the connection, and gets a credential for ten minutes.
  With it the person reads the team log, throws out her own devices, lets one in and stops what stands lower. So a
  recovery is an entry of the team log like every other one. The keys that wait for the way are given only to the new
  device, when its wait is over.
- **Four stories.** A thief has the phone with its PIN and locks Anna's laptop: she types the paper code there, the
  phone is out at once, and after 48 hours the laptop writes again. A thief has the paper: only a second owner, or an
  admin for an employee, can stop him. Two contacts work against Anna: her paper stops them and brings her back in after
  48 hours. She has lost everything but two friends: she is in after 14 days.
- **What this does not cover:** laptop and paper are stolen together and nobody else is in the account; somebody has a
  copy of the paper (who begins first wins); a thief with the phone makes a new set of ways and nobody hears of it for
  30 days.

Further rules:
- **No security questions**, and every account has the paper code from its first entry on.
- **Escrow** is the company's way for managed members (7.6): a fresh single sign-on (SSO)[^sso] attestation for the
  person (necessary, never sufficient), **plus** escrow[^key-escrow] opened by the threshold, with its own wait.
- **Strangers take no place.** A request for a new device from somebody without a credential is taken only with the word
  of the company's sign-in, checked before anything is kept.
- **Notice.** Every enrollment emits `log_appended` from the metadata group to every admin and to the person's devices.
- **Helpdesk** may only open a recovery request and check the fingerprint phrase with the person out of
  band[^out-of-band].
- **Device evidence** counts only as a mobile device management (MDM)[^mdm] certificate tied to the company's inventory.
  A Trusted Platform Module (TPM)[^tpm] or Secure Enclave[^secure-enclave] attestation[^attestation] proves genuine
  hardware, not a company device.
- **Binding to the person.** The request carries the SSO attestation, and the approver checks its subject.
- Rate limits apply per person, and an entry goes into the signed log.

**Opening someone's data through escrow** (a leaver's handover, a legal request) needs:
- an `escrow_open` entry with a reason, signed by two different admins from hardware-bound keys, each with a passkey
  assertion with user verification[^webauthn];
- notice to the person (if active) and every admin;
- **72 h** for an active member, during which the person or any other admin can object; no wait for a member already
  offboarded by a quorum[^quorum].

**Single-admin workspaces**: the owner plus the paper code. The app recommends a second **owner**: an admin cannot let
an owner's device in.

**Who can never do it, by construction**: Azlin (zero-knowledge[^zero-knowledge]), the IdP and SCIM (they can only
suspend), helpdesk, the key agent alone, a single admin (except the single-admin case above, with its wait and notice).

### 7.6 Escrow and the key agent

**What escrow[^key-escrow] is.** In a business, the company must be able to get at a member's data when that person:
- loses every device (recovery, 7.5);
- leaves (handover to the manager);
- is subject to a legal request.

Without escrow, a member's keys exist only on their own devices, and losing them all loses the data. Escrow is a company
recovery key. Each **managed** member's member key is also wrapped[^key-wrap] to it (`reg_wrap` kind `escrow`). Private
members and family members are never escrowed.

**Where it is used**: only in those three cases. The everyday paths never touch escrow:
- a new device from the person's own device;
- key rotation after a removal, done by a remaining manager's device or the key agent;
- grants to new members, wrapped by a device that holds the space key.

**How it is held: threshold, never in one place.** The escrow key is split among holders, for example 2 of 3: two
admins' devices and optionally the key agent.
- Opening uses **threshold decryption**[^threshold-decryption] (envelope alg 7, on Ristretto255[^ristretto255]): each
  holder contributes a partial result, and the recipient combines them. No device ever reconstructs the whole escrow
  key.
- Every opening needs an `escrow_open` or recovery entry that the holders check before they contribute.
- **Every opening needs two different people**: the one who asks (the person in a recovery, or an admin) and an admin
  holder who contributes, never the same person. The key agent's share never stands in for a person.

**The key agent** is the company's headless[^headless] service on its own machine, installed by AzWorkspace over Secure
Shell (SSH)[^ssh]:
- It is **one escrow holder among several**, so it never opens escrow alone.
- It contributes automatically when its checks pass: the identity provider's (IdP's)[^idp] own signed ID token[^jwt] for
  the person, checked against the IdP's published keys (never the identity service's attestation, which anyone who can
  deploy to the Worker's[^cloudflare-worker] account could mint), the mobile device management (MDM)[^mdm] inventory
  certificate and the policy. A lost-laptop recovery through escrow then needs the agent plus one admin holder other
  than the asker, plus the wait of an opening (5.10).
- It performs forward key rotation when it holds the space key through a grant.
- It processes the identity service's leaver suspensions.
- It can wrap keys for attested[^attestation] release under a `release_policy`.

Its share may sit in a hardware security module (HSM)[^hsm], a cloud key management service (KMS)[^kms] or
Vault[^vault]. It is never a Worker: a Worker secret is readable by anyone who can deploy to the account.

### 7.7 Networks, device management, versions

- **Networks.** Section 3.7 (open question: reach without UDP) applies, with no transport inspection. A self-hosted
  cluster can live on the internal network behind the company VPN, with seeds in internal DNS[^dns]. "Only from the
  company network" is the identity provider's (IdP's)[^idp] conditional access[^conditional-access]; a workspace
  allow-list checked in RAM is later.
- **Mobile device management (MDM)[^mdm] deployment**:
  - Apps ship as signed packages (PKG, MSI/MSIX[^installer-packages]; managed apps on iOS and Android) for Intune, Jamf,
    Kandji, Workspace ONE and Google endpoint management.
  - Settings are managed through macOS profiles (`com.azlin.workspace`, one domain per app), Windows
    `HKLM\Software\Policies\Azlin`, Linux `/etc/azlin/policy.toml` and AppConfig[^appconfig] on mobile.
  - The lockable settings are storage profile and anchors, allowed mail options, allowed profiles, telemetry and update
    channel.
  - A locked setting shows as locked.
  - Apple's local-network permission (LAN sync, finding a home server, 2.21) cannot be pre-approved by MDM on macOS, so
    the admin guide documents the prompt users will see.
- **Device evidence** is an MDM-issued device certificate (Simple Certificate Enrollment Protocol (SCEP)[^scep]) tied to
  the inventory.
- **Wipe**: `azlin wipe --all` for MDM scripts deletes keychain items and caches. On a personal device (bring your own
  device, BYOD), what was already downloaded stays, and the product says so.
- **Versions**:
  - The release channels are stable, plus an extended channel for companies.
  - With `updates = managed_by_mdm` the app never updates itself.
  - A workspace minimum version applies on top of the global one (`ClientMinimum`, `client_too_old`).
  - Services roll out and back with their platform (Cloudflare[^cloudflare] versions), and the storage layer with its
    staged rollouts.
  - Apps use the system's package manager where one exists; Azlin's own update channel is used only where none applies
    (Windows).
  - The Rust crates go to crates.io[^crates-io] last, after the apps ship.
- **Maps** (AzMaps): routing tiles for Europe and North America come first.

### 7.8 Secrets: who holds them, when they rotate

- The **device keys** are held by the device, hardware-bound. They rotate on reinstall or loss.
- The **member key** is wrapped[^key-wrap] to the member's devices (and escrow[^key-escrow] if managed). It rotates on
  device compromise.
- The **group and space keys** are wrapped to members and groups. They rotate on every removal (forward), and on a
  schedule if policy says.
- The **link and request keys** are held in the link's fragment[^url-fragment], and by the ingress[^mail-ingress]
  (public half only). They rotate on expiry and revocation; the mailbox request rotates at its owner's offboarding.
- The **DomainKeys Identified Mail (DKIM) key**[^dkim] is held by the sending relay[^sending-relay] only. It rotates on
  the relay's schedule; never on devices.
- The **escrow key shares** are held on admins' devices and in the key agent's hardware security module (HSM)[^hsm] or
  key management service (KMS)[^kms]. They rotate by a ceremony[^key-ceremony] when a holder leaves.
- The **OpenID Connect (OIDC)[^oidc] client credentials and System for Cross-domain Identity Management (SCIM)[^scim]
  token hashes** are held by the identity service. They rotate by key rollover, on a schedule, and when an admin leaves.
- The **Lightweight Directory Access Protocol (LDAP)[^ldap] and Google credentials** are held by the company's sync
  agent. They rotate on the company's schedule.
- The **ingress requests** are held by `azlin-deliver`. They rotate on expiry and at the mailbox owner's offboarding.
- The **Cloudflare[^cloudflare] API token** is account-owned (8.3), scoped (DNS, Workers), kept in each
  admin device's keychain[^keychain], long-lived and revocable. It rotates when an admin leaves.
- The **map, release and payments keys** are held in the operator Keychain; the payments service, with 2-of-3 shares
  (2.4). They rotate by ceremonies.
- **A cluster's root key** is held in its recovery kit only, offline (2.19). It never rotates; it vouches for each new
  map key.
- **A metadata group's identity and credential keys** are held by the voters, sealed through the Raft[^raft] log (2.4).
  The credential key rotates every 30 days, certified by the identity key and tried before it is used.

### 7.9 Storage for teams

- **Structure**: there is a managed personal space per employee ("My files"), a space per department (granted to its
  group), and spaces per project. External sharing is by policy.
- **Partitioning**: separate spaces are the boundary. A restricted sub-folder is its own space (5.4).
- **Quotas**: account quota -> per-member caps -> per-space soft limits. Versions and trash do not count.
- **Lifecycle**: offboarding hands the managed personal space to the manager through escrow[^key-escrow]. Retention,
  holds and locks apply per space; audit goes through the access log (5.14).

### 7.10 The editor notifies (content); the metadata group notifies (security)

**Rule**: the device that makes a change announces it to everyone involved. No server sends content notifications, runs
schedules or fires reminders, so no single server failure silences a workspace. **Security notices are the
exception**: they come from the metadata group (`log_appended`), because in an attack the acting device is the
attacker's.

Who must know, and the channel:
- **People with access to the space** learn from the change itself, through `watch`.
- **Internal people without access** (an invitee, a mention) get a sealed notice dropped into their inbox space through
  its request.
- **External people** get mail: iCalendar[^icalendar] REQUEST/CANCEL (iTIP over iMIP, RFC 5546, 6047), share notices and
  meeting summaries, through the sending relay[^sending-relay].
- **People in a live call or conversation** learn from the peers, directly over iroh[^iroh] (6.4).

Further rules:
- **The outbox is a file in the editor's own space**, committed before the edit returns. If the editing device goes
  offline after that, another of the editor's devices finishes sending.
- **Idempotent**[^idempotent]: sending uses the iCalendar `UID` and `SEQUENCE` and the message ids. Duplicates show
  once; the higher sequence wins. Conflicting edits merge in the repository (three-way merge[^three-way-merge] exists),
  and both editors notify.
- **Replies** go to the organiser the same way. **Reminders** are computed on every device.
- **Offline limits, per product**:
  - Drive: none.
  - Calendar: if the only device closes before the outbox syncs, nothing is sent until it comes back.
  - Free/busy: stale until the owner's device runs.
  - Meeting summaries: wait for the owner's local transcription.
  - Chat: none (peers and the log).
  - (open question: should the key agent's host run an optional always-on sender?)

### 7.11 Offboarding: one action, a resumable checklist

1. **Suspend**: credentials end at once (registry revocation); single sign-on (SSO)[^sso] attestations stop.
2. Leave every group, space and conversation.
3. Rotate the keys of every group and space he could read (forward). A remaining manager's device or the key agent does
   it.
4. **Revoke what he created**: his links and requests; grants he issued to other accounts (for example his personal
   one); `follow_latest` re-pointing.
5. Mail: rotate his mailbox's ingress request; route his address to the manager, an auto-reply or rejection. Sending
   ends with his assertions (no DomainKeys Identified Mail (DKIM)[^dkim] rotation needed).
6. Calendar: transfer ORGANIZER[^icalendar] of his future events to the manager and notify the attendees.
7. Meet: org-mode access ends with his assertions. Rotate the secrets of recurring public rooms he created.
8. Hand his managed spaces to the manager through `escrow_open`, if policy allows. Private members' spaces cannot be
   handed over, by design.
9. Ask his devices to wipe; the mobile device management (MDM)[^mdm] wipe on company devices.
10. The signed log entries form the audit trail.

With System for Cross-domain Identity Management (SCIM)[^scim], a leaver in the identity provider (IdP)[^idp] starts
step 1. The steps that need keys wait for the key agent or an admin device.

**Limits that zero-knowledge[^zero-knowledge] sets** (stated in the product):
- A removed member keeps what his devices already decrypted, and a remote wipe is a request.
- Data written before the rotation stays readable with old keys he may have cached. A "re-key space" action re-encrypts,
  at the cost of re-uploading every chunk.

---

## 8. AzWorkspace

### 8.1 The business model

- **Azlin sells storage** (`storage.azlin.io`) and runs `meet.azlin.io`.
- The user owns:
  - the Cloudflare[^cloudflare] account (the user pays Cloudflare);
  - the domain (the user is the registrant[^domain-registrar] and pays the registrar);
  - the mail ingress[^mail-ingress] and the sending relay[^sending-relay];
  - the Domain Name System (DNS)[^dns].
- **AzWorkspace** is the free app for users: a graphical user interface (GUI) for non-technical people, used for setup
  and as the team's admin console. It pulls Azlin's released Workers[^cloudflare-worker] from Azlin's GitHub and
  deploys them onto the user's account.
- **Mail on a domain of one's own** needs the domain, a small server for Stalwart[^stalwart] and storage at Azlin. Azlin
  earns only on storage.
- The sending relay (Cloudflare's Email Service) needs Workers Paid ($5/mo on the user's bill). A business sends
  through Stalwart[^stalwart] or a typed Simple Mail Transfer Protocol (SMTP)[^smtp] relay provider instead (6.3).
- **AzCtl** is the operator app (1.1).

AzWorkspace (the user's app), AzCtl (the operator's app) and the apps (AzDrive, AzMail, AzMeet, AzCalendar,
AzContacts, AzNotes, AzChat) differ as follows:
- **For**:
  - AzWorkspace: non-technical people: a person, a family, a small company's owner, a team admin.
  - AzCtl: technical people: Azlin's operators, a self-hoster's IT.
  - Apps: everyone.
- **Sets up**:
  - AzWorkspace: Cloudflare account, domain, mail, DNS, storage choice, meetings, people, the company's identity, key
    agent, relay.
  - AzCtl: a storage cluster (servers, ISO, map, releases, backups) and Azlin's operator services.
  - Apps: nothing; the user signs in.
- **Manages**:
  - AzWorkspace: people, groups, spaces, mail addresses, policies, offboarding, billing for storage.
  - AzCtl: capacity, health, repair, rollouts.
  - Apps: the user's own data.
- **Lives in**:
  - AzWorkspace: the azul repository, on `azcloud-kit`.
  - AzCtl: the azul repository (`apps/azctl`, `iso/crates/azctl`).
  - Apps: the azul repository.

### 8.2 How it speaks

- **Plain words**: the app asks "How should your mail arrive?", not about an "MX[^mx-record] ingress", and it says
  "Your mail is working", not a list of records. Technical detail sits behind "Details".
- **Every technical step is automated.** The user decides; the app does the Domain Name System (DNS)[^dns] work, the
  deployments and the keys. Where the user must act on someone else's site (signing up at Cloudflare[^cloudflare],
  paying for a domain), the app shows that site in its webview[^webview] and says what to do.
- **A step that no graphical user interface (GUI) can automate is a guided step**, never terminal work: a port-25
  unblock ticket[^port-25], a pointer (PTR) record[^ptr-record], registering the app in the identity provider
  (IdP)[^idp] for single sign-on (SSO)[^sso] and the System for Cross-domain Identity Management (SCIM)[^scim], and
  renting a server for Stalwart[^stalwart] or the key agent.
- **Safe defaults**: each question has one recommended choice, and nothing irreversible happens without a clear
  question.
- **Problems are said as what to do**, never as raw errors.

### 8.3 From zero to a working workspace (the business owner's path)

```mermaid
flowchart TB
  S0["New workspace, or join by invite"] --> S1["Cloudflare account in a webview"]
  S1 --> S2{"Domain"}
  S2 -- "buy" --> S2A["Cloudflare Registrar at cost; the user is the registrant"]
  S2 -- "on the account" --> S3
  S2 -- "elsewhere" --> S2B["move its DNS to Cloudflare, guided, or the server path for mail"]
  S2A --> S3["scoped API token, kept in the keychain"]
  S2B --> S3
  S3 --> S4{"How should mail arrive?"}
  S4 -- "a server of yours" --> S5
  S4 -- "none: AzMail only" --> S5
  S5["DNS written for that choice"] --> S6{"Storage"}
  S6 -- "storage.azlin.io, default" --> S6A["buy storage: checkout and claim"]
  S6 -- "your own cluster" --> S6B["its profile: invite with anchors; runs with AzCtl"]
  S6A --> SM{"Meetings"}
  S6B --> SM
  SM -- "public, default" --> SMA["meet.azlin.io"]
  SM -- "your own" --> SMB["meet.your-domain with access rules"]
  SMA --> S7["Install: Stalwart, sending relay, meet if chosen, mailbox requests, identity service if SSO"]
  SMB --> S7
  S7 --> S8["People and policies: invite, groups, roles; SSO; key agent"]
  S8 --> S9["Check: a test mail is filed, a room opens, a file syncs"]
```

1. **Cloudflare account**[^cloudflare]: the user signs up in an in-app webview[^webview] that shows Cloudflare's own
   pages, and enters the user's own payment details there. More providers (GoDaddy and others) are added later, as
   typed providers.
2. **Domain**: the user buys a domain at Cloudflare Registrar[^domain-registrar], picks one that is already on the
   account, or moves a domain's Domain Name System (DNS)[^dns] to Cloudflare (a guided nameserver[^nameserver]
   change); otherwise the server path for mail applies. A domain registered at Cloudflare must use Cloudflare's
   nameservers and cannot move to another registrar within 60 days of registration; the app says so before buying.
3. **API access**: AzWorkspace needs an application programming interface (API) token[^api-token] scoped to DNS edit
   on the zone and Workers[^cloudflare-worker] scripts. AzWorkspace opens Cloudflare's
   token-template URL prefilled with these scopes, and the user confirms. The token is account-owned, so it outlives
   the person who made it (open question: confirm the flow for getting the token). The token is kept in the
   operating-system (OS) keychain[^keychain] of each admin device, is revocable, and is never sent to Azlin. Setup
   also adds a second super administrator to the Cloudflare account.
4. **"How should your mail arrive?"** The options are: a server of the user's over Secure Shell (SSH)[^ssh] or a new
   virtual machine (VM)[^virtual-machine], both with Stalwart[^stalwart]; or none.
5. **DNS** records are written for that choice: mail exchanger (MX)[^mx-record], Sender Policy Framework (SPF)[^spf],
   DomainKeys Identified Mail (DKIM)[^dkim] (the sending relay's[^sending-relay]), Domain-based Message
   Authentication, Reporting and Conformance (DMARC)[^dmarc], Mail Transfer Agent Strict Transport Security
   (MTA-STS)[^mta-sts], TLS[^tls] Reporting (TLS-RPT)[^tls-rpt], and `_azlin`.
6. **Storage**: either `storage.azlin.io` (the existing checkout and claim of `azcloud-kit`) or a self-hosted
   cluster's profile.
7. **Meetings**: the default is the public service at `meet.azlin.io`. The alternative is the meet service in org mode
   at `meet.<domain>`, which runs as a Worker with D1[^cloudflare-d1] or on a server. The install asks who may create
   meetings, who may join by default, and how guests are admitted.
8. **Install**: AzWorkspace installs Stalwart with `azlin-deliver`, the sending relay, the meet service if
   chosen, the mailbox requests, the identity service if the company has an identity provider (IdP)[^idp], the
   routing, and the `_azlin` record.
9. **People and policies**: the admin invites people (by link, or by mail from the admin's AzMail) and sets up groups
   and roles. For companies, this step also covers single sign-on (SSO)[^sso], device approval, managed members,
   escrow holders, the key agent, external sharing and retention.
   - **Your other devices**: the user connects their phone and other computers by QR code (7.4).
   - **Your paper key**: the user saves the recovery PDF through the file dialog (7.4).
10. **Check**: a mail to `postmaster@<domain>` arrives and is filed, a room opens, and a file syncs.
11. **Moving off Google Workspace or Microsoft 365** (optional). The admin gives AzWorkspace one export: a user's
    Google Takeout[^google-takeout], or the organization's Data Export from Google's admin console (or Microsoft's
    export). AzWorkspace imports every product into the right app in one run, user by user, into the folders and
    spaces it already set up. No OAuth[^oauth] app is needed for this path. What each Google export holds and where it
    goes:
    - **Drive**: files, with Docs, Sheets and Slides as `.docx`, `.xlsx`, `.pptx`. They are imported into AzDrive, and
      azul-writer, azul-sheets and azul-show open them.
    - **Gmail**: `.mbox`[^mbox] files, with labels in the `X-Gmail-Labels` header. They are imported into the mail
      space, with labels as labels.
    - **Calendar**: `.ics`[^ics] per calendar. They are imported into AzCalendar.
    - **Contacts**: `.vcf`[^vcf]. They are imported into AzContacts.
    - **Keep**: HTML and JSON. They are imported into AzNotes.
    - **Tasks**: JSON. They are imported into AzTasks.
    - **Chat**: JSON per space. They are imported into AzChat conversation spaces.
    - **Photos**: the files and a JSON per photo with time and place. They are imported into AzDrive, with time and
      place kept.
    - **users, groups**: the admin's user and group lists, or the directory sync agent. They are imported into
      AzWorkspace (7.3).
    - **Sharing is not in the export.** The export does not say who could open which file: Drive's sharing comes only
      through Google's APIs, which need Google's app verification. Until that verification passes, AzWorkspace
      recreates sharing from the groups and asks the admin about the rest.
    - Exports from Dropbox and OneDrive come in the same way (folders). Then AzWorkspace switches the MX records and
      removes Google's SPF include.
    - **Reading Gmail directly** needs Google's restricted full-mailbox scope: Google's verification, a yearly Cloud
      Application Security Assessment (CASA)[^casa] when mail passes a server, and 100 users before verification.
      Outlook.com and Exchange Online accept only OAuth for the Internet Message Access Protocol (IMAP)[^imap]. So the
      OAuth verification starts early, and archive import is the path until it passes (check).

**The setup engine**:
- The engine works in three phases: plan, apply, verify. It supports dry runs[^dry-run] and recorded
  fixtures[^recorded-fixtures] (the pattern of azctl's providers).
- Every step is idempotent[^idempotent] and resumable, and asks before anything that costs money.
- State is a local file until storage exists. Once storage exists, it is files in the workspace's admin space, sealed
  and synced to every admin device. Secrets never go there.

**Workers on the user's account**:
- **Which Workers**: the sending relay, the meet service in org mode, and the identity service. Incoming mail never goes
  through a Worker.
- **Where they come from**: Azlin's GitHub releases, which are signed in Azlin's release chain, activated by the phone
  approval (2.19) and listed in the transparency log[^transparency-log] (2.20). AzWorkspace verifies the signature,
  the activation and the log's inclusion proof[^inclusion-proof], and deploys through Cloudflare's API. It reuses
  `iso/crates/azctl/src/ctl/workers.rs`, which is moved into a shared crate[^crate]. There is no `wrangler`[^wrangler]
  on the user's computer.
- **Updates**: AzWorkspace offers an update at each release, and applies it automatically if the user has opted in.
  Cloudflare keeps the previous version, so a rollback is one step.
- **Limits**: AzWorkspace checks the plan's limits (CPU per invocation, subrequests[^subrequest],
  daily requests) and shows them before install (values to confirm against current documentation).

**If the Cloudflare account is locked** (billing, an abuse report, a lost second factor), the domain, DNS, mail in and
out, SSO and org-mode meet stop together. So AzWorkspace keeps the zone and the mail routing exported in the admin
space. Its "Cloudflare locked" runbook moves DNS to another typed provider and mail to the Stalwart path. The second
super administrator (step 3) covers a lost second factor.

### 8.4 Discovery and profiles

Azlin's names, and what runs at each:
- `storage.azlin.io`: the storage seeds.
- `meet.azlin.io`: the public meet service, which does rendezvous only[^rendezvous-service].
- `azlin.io`: a static page with the app downloads, the Impressum[^impressum] with the legal address (3.9), and the
  target of requests and invites (opened by the apps).
- `drive.azlin.io`: AzDrive for the browser, where links open, and its bridge (6.11).
- `mail.azlin.io`: AzMail for the browser: static files, a front end only (6.3).
- `calendar.azlin.io`, `contacts.azlin.io`, `docs.azlin.io`, `notes.azlin.io`, `tasks.azlin.io`, `passwords.azlin.io`:
  the other apps for the browser, named as Google names its own (6.11).
- `pay.azlin.io`: the payments service: return pages, card fields, webhooks[^webhook].

There is no `id.azlin.io`, and `mail.azlin.io` runs no mail.

- **A workspace on its own domain** publishes this Domain Name System (DNS)[^dns] record, of type TXT[^dns-txt]:
  `_azlin.<domain> TXT "v=azlin1; a=<account id>; g=<genesis hash>;
  s=<storage profile>; i=<identity URL>; m=<meet URL>; r=<relay names>"`.
- The record is a **pointer**: it is unsigned and is read before sign-in.
- **The pin is the genesis entry's hash**[^genesis-entry], which never changes, unlike any device key.
- **Trust** comes from the invite or the mobile device management (MDM)[^mdm] profile, which carry the pin and the
  cluster anchors[^trust-anchor]. On the "type your work address" path, trust comes from trust on first
  use[^trust-on-first-use] plus the identity provider (IdP)[^idp] sign-in. DNSSEC[^dnssec] is used where available.
- **Seeds do not serve workspace manifests**, because that would be a pre-auth lookup from domains to accounts.
- Every app ships the profile "Azlin" and adds one profile per workspace that someone signs in to. Profiles never
  share keys, connections or tickets[^resumption-ticket].

### 8.5 Managing the workspace

AzWorkspace manages these areas; each one is built on what is named:
- **People**: invite, roles, devices, suspend, offboard. Built on the team log.
- **Groups**: nested groups, proposals from the identity provider (IdP)[^idp]. Built on the team log and group keys.
- **Spaces**: shared drives, team folders, conversations, access, external sharing, links. Built on spaces, grants and
  chains.
- **Mail**: addresses, aliases, lists, shared mailboxes, ingress[^mail-ingress] health, sending relay[^sending-relay].
  Built on the ingress's and relay's admin application programming interfaces (APIs).
- **Meet and chat**: who may create and join, guests, recording policy, conversations. Built on the meet service's
  admin API and on conversation spaces.
- **Security**: policies, single sign-on (SSO)[^sso] and System for Cross-domain Identity Management (SCIM)[^scim],
  escrow holders, key agent, audit, retention and holds. Built on sections 5 and 7.
- **Billing**: the storage plan, seats; invoices kept by the client. Built on prices from the seeds, the provider's
  checkout and the payments service.
- **Leaving**: "export everything, decrypted": files as folders, mail as mbox[^mbox], calendars as ics[^ics], contacts
  as vcf[^vcf]. Built on the apps' export, on the published format, and on the reader command-line interface (CLI),
  described below.

- **Several workspaces in one app**: a switcher lets one person run a personal workspace, the company's workspace and
  those of clients. Each workspace keeps its own keys, profile and colour, as AzCtl's projects do (2.19).
- **Nobody is locked in, even if Azlin is gone**: the storage format is published as a specification, and a standalone
  open-source reader CLI decrypts an export, or a whole account with its recovery key, without any Azlin server.
- **E-invoices**[^e-invoice] (local, no cloud). German businesses must be able to receive e-invoices since 1 January
  2025. Issuing them is mandatory from 2027 for businesses above EUR 800,000 turnover and from 2028 for all
        (XRechnung[^xrechnung] or ZUGFeRD[^zugferd], not its MINIMUM or BASIC-WL profiles; check). Invoices are made
        in the client, so:
  - AzDrive renders the ZUGFeRD PDF for business customers and offers the XRechnung XML for public-sector buyers.
  - **printpdf** gains embedded files with `/AF` and `/AFRelationship`[^pdf-associated-files] and PDF/A-3b[^pdf-a-3b]
    output: an sRGB output intent[^srgb-output-intent], embedded fonts, and Extensible Metadata Platform (XMP)[^xmp]
    with `pdfaid` and the Factur-X schema.
  - A separate **`einvoice` crate**[^crate] holds one invoice model after EN 16931[^en-16931]. It writes the model as
    UN/CEFACT Cross Industry Invoice (CII)[^cii] for ZUGFeRD / Factur-X (profile EN 16931 or EXTENDED), and as CII or
    Universal Business Language (UBL)[^ubl] for XRechnung (with the Leitweg-ID[^leitweg-id]).
  - Continuous integration (CI)[^ci] validates with veraPDF[^verapdf], the KoSIT validator[^kosit-validator] and
    Mustang[^mustang] (Java in CI only, nothing at runtime).
  - `azctl money` reads suppliers' ZUGFeRD and XRechnung invoices into Azlin's books with the same crate.
  - Consumer invoices need none of it.

**Enterprise policies come from two sources, and both are respected**: device-managed settings (7.7) and workspace
policies in the team log (5.10).
- The storage layer enforces the workspace policies; AzWorkspace shows and edits them.
- Setup respects both sources: a step that a policy forbids is not offered, and a policy that needs something (SSO
  required) becomes a step.

### 8.6 The final acceptance test

**Azlin installs its own `azlin.io` workspace with AzWorkspace, through the graphical user interface (GUI).** That
proves any user can self-host.
- **Steps**:
  - `azlin.io` is put on Cloudflare[^cloudflare].
  - Mail runs through the Worker[^cloudflare-worker] and the sending relay[^sending-relay], deployed by AzWorkspace.
  - **Meetings at `meet.azlin.io` are used like any customer would use them.** AzCtl, not a workspace, deploys the
    public service itself. Org mode is exercised on a second test domain.
  - Storage runs at `storage.azlin.io`.
  - The team is invited, with groups, policies, single sign-on (SSO)[^sso] against a test identity provider
    (IdP)[^idp], and a key agent.
  - One person is offboarded as a drill.
- **Pass**: no step needs a terminal, a config file or someone who knows the internals.
- **Fail**: anything that Azlin's staff must do by hand and that is not a guided step is a bug in AzWorkspace.

### 8.7 White label: your domain, Azlin's storage

This flow is for a company or a freelancer who wants Azlin under their own name without buying servers. AzWorkspace
has a flow of its own for it, "Your domain, our storage":
1. **Storage**: a business account on `storage.azlin.io`, bought in the flow (2.4).
2. **Domain**: the customer's own (the domain step of 8.3).
3. **What AzWorkspace installs on the customer's accounts**:
   - `drive.<domain>` and `mail.<domain>`: the same WebAssembly (wasm)[^webassembly] apps as `drive.azlin.io` (6.11),
     as static files with the customer's name, logo and colours.
   - The bridge (3.7) of these front ends, on a Fly.io[^fly-io] machine or on a virtual machine (VM) of the
     customer's. The bridge needs User Datagram Protocol (UDP)[^udp], so it cannot be a Cloudflare
     Worker[^cloudflare-worker]. It sends packets only to the nodes of `storage.azlin.io`.
   - The short-link service with its own database (below).
   - The mail services of 6.3, as for any workspace.
4. **Links** made there carry the customer's domain. The short-link database and every link key stay with the
   customer. Azlin stores ciphertext[^ciphertext] and never sees a link's key or the short-link table.
5. **Who answers for what**: reports about a link go to the customer, because the domain and the link database are the
   customer's. Azlin can still pause an account or block a link id that it is given (3.9). An authority that holds
   only the customer's short URL cannot tell Azlin which link to block, so the authority's request goes to the
   customer.

**Short links: a service on the customer's own domain.** Azlin runs no short-link service. A freelancer or a company
that shares with outside people gets one on its own domain. AzWorkspace installs it with or without the rest of this
flow.
- **What it is**: a small service in the pattern of 6.2, either a Worker on the customer's Cloudflare account or a
  native binary on any server. A request to `share.example.com/<slug>` forwards the browser to the long link.
- **Blind by default**: the short link carries a short key in its own URL fragment[^url-fragment]
  (`share.example.com/q4-report#Kp3v9...`, about 22 key characters), and the service stores the long link encrypted
  under that key. The customer may instead let the service store the full long link (a setting, on their own server).
- **Nice to use**:
  - In AzDrive's share dialog, "Copy link" copies the short link whenever the workspace has the service.
  - AzDrive suggests a readable name from the file or folder ("q3-report"). The name is editable and checked to be
    free. It reveals nothing, because the key is still in the fragment.
  - A QR code appears beside the link, and "Copy as message" copies a short ready-to-paste text.
  - Link previews in chat apps show only the workspace's name and logo and "Shared files", never file names.
  - An optional branded page (logo, colours) can show before the files open.
  - **Re-pointing**: the same short link can move to a newer version or to another folder ("latest invoice") without a
    new link.
  - Expiry, counters, pause and revoke are in the same dialog and in "My links".
- The native apps stay Azlin's; they open the customer's links and show the customer's name where the link or space
  carries it.
- The front end runs on the customer's own accounts. Storage is priced as for any business account.

---

## 9. What goes away

### 9.1 What goes away from the storage layer

- Cloudflare[^cloudflare] goes away from the storage layer: both Workers[^cloudflare-worker] (the token server, and
  the azworker deploy for Azlin's own storage infrastructure), the load balancer[^load-balancer], the Automatic
  Certificate Management Environment (ACME)[^acme] challenge zone, and the "platform" exemption for Cloudflare in the
  provider rules.
  - Cloudflare stays where the apps need it: users' Workers, Azlin's public meet.
  - The wasm32 builds[^webassembly] of shared crates[^crate] stay.
- The second Domain Name System (DNS)[^dns] provider goes away; it exists only as a Cloudflare fallback. One fallback
  name stays.
- The certificate authority (CA)[^certificate-authority], ACME, per-node DNS names and path-style S3 hostnames[^s3] on
  nodes go away, and the `s3s`[^s3s] HTTP front goes away once `azlin/1` lands.
- The token server's always-on upkeep goes away: node Turso[^turso] token renewal, and block-secret and credential
  minting.
- `admin_from` and `peers4` as access control, and `control_url` compiled into the image, go away.
- The block store and its code go away once the local stack and the end-to-end suites run on the map. Nothing is
  migrated and no two stores run side by side, because no customer data exists.

---

## 10. Open questions

Open decisions and checks are numbered O1, O2, ... This document marks each one in its text as "(open question: ...)", without the number. These numbers belong to
these questions:
- **O1**: how a company deploys the relay for devices on networks that block UDP (3.7, unit S21 in 11.1, 12).
- **O2**: which platform carries the Worker type of the mail ingress (6.3, 12).
- **O4**: confirming the flow for getting the Cloudflare API token (8.3).
- **O10**: what a compliance lock means for an unpaid account (5.8).
- **O12**: the directory service that "Share by handle" waits for (5.12).
- **O14**: an optional always-on sender on the key agent's host (7.10).
- **O17**: whether QUIC between nodes replaces WireGuard (3.6, unit S35 in 11.1).
- **O18**: whether the native apps may fall back to the bridge of `drive.azlin.io` on a network that blocks UDP (3.7).
- **O19**: a join through a running node over `azlin/1`: not built, and kept as a fallback in case pasting `node.json`
  proves cumbersome in practice (2.2).

---

## 11. Build plan

**The order.** The build gets everything onto the new engine, one milestone at a time, iterating on each milestone
before anything advanced starts.

1. **M1, the node.** This milestone delivers `azlin/1` over UDP (User Datagram Protocol)[^udp] only,
   WireGuard[^wireguard] between nodes, the eXpress Data Path (XDP)[^xdp] gate, the new image with the push join
   (`node.json`), the eight control databases, and many tests for databases falling out of step. It consists of the
   units S1-S6, S10-S12, S31 and S32 (S4 with its de-sync tests).
2. **M2, the core loop.** This milestone delivers AzDrive on the desktop, `storage.azlin.io`, files exchanged between
   two desktop apps, and "copy link". It needs enough of S7-S9 and S13-S16 for one person's spaces, their devices and
   links. Accounts are by invite until the payments service is moved.
3. **M3, everything else**, is built in the waves below.
4. **Last**, the build delivers ShareDot (A19) and runs the suites on Windows and Linux machines (only type-checked
   until then).

**The operator's commands** are the target command-line interface (CLI) and the nouns of AzCtl's pages. The full
reference is `iso/docs/COMMANDS2.md`.

- The commands are `ping`, `watch`, `logs`, `server`, `disk`, `map`, `db`, `config`, `release`, `keys`, `backup`,
  `account` and `money`.
- `map` has `plan` and `apply` for every change to the cluster's shape, signed once.
- Developer-only commands: `dev`, `test`, `build` and `trial`.

**Definitions**

- **v1** is contract 4: every format, verb and table of section 5, all built.
- **Launch** is the first public release.
- **Before launch**, a private beta runs with about 10 users. The cluster grows past stage 0 (2.17) after
  that.
- Personal accounts may open first. **Business accounts open only when** managed members, escrow
  (threshold)[^key-escrow], the quorum, the hold, the key agent, single sign-on (SSO)[^sso] and SCIM (System for
  Cross-domain Identity Management)[^scim] are live (the full system at launch).

**How units are written.** Each unit gets a blind check-compile (macOS and Linux). Unit tests are written with the
code and run after each wave. Chaos[^chaos-testing] and end-to-end (e2e) tests run at the end. The running closeout
lanes own `azlin-token`, `iso/schema`, parts of `azlin-proto` and `azinit`; units touching those start when the lanes
finish.

**Keeping the build on this plan.** The aim is to find drift (the code departing from this plan) fast and correct it:

1. **The contract first, and enforced.** S5 turns formats, verbs, status codes and limits into machine-readable
   fixtures (`azlin-contract`), and tests fail when code and contract differ. Tests also parse this document's own
   tables, which are kept in tables.md (the verbs, the status classes, the limits, the database tokens, the link
   options), as `sync-chaos/test_synchaos.py` already reads the rule tables of 6.10 there, so a table edit or a
   code drift fails a test.
2. **"Done" means named checks pass.** Each unit gets a short list of acceptance checks, one per rule it implements (a
   test, a scenario, a measurement). A unit is done when they pass, not when it compiles.
3. **Briefs quote the plan.** Each unit's brief contains its sections verbatim. The code cites the section it
   implements, and reviewers compare the code with the cited text.
4. **A drift register instead of silent changes.** When the plan is wrong or impossible, the agent stops that part and
   writes a short proposal (what, why, which section). The owner decides; the plan changes first, then the code.
5. **A conformance audit after each wave.** A separate read-only agent compares the merged code with the sections the
   wave covered and lists what is missing, different or extra. The owner decides per item: fix the code or change the
   plan.
6. **The old path runs until the new one passes.** The S3-over-iroh path[^s3][^iroh] runs until `azlin/1` passes its
   checks, the token Worker[^cloudflare-worker] runs until the payments service passes, and the old cluster remote
   procedure call (RPC)[^rpc] runs until WireGuard's does.
7. **A planned second pass.** Each phase ends with a conformance wave that only closes the audit's items.

### 11.1 Phase 1: storage layer

Phase 1 consists of the units below, in table order, each with the units it depends on (full table: tables.md, 11.1).

- **S1** Kernel options.
- **S2** Software floor. Depends on S1.
- **S3** XDP (eXpress Data Path)[^xdp] program and loader. Depends on S1.
- **S4** Eight databases. Depends on the closeout lanes.
- **S5** Contract 4 first.
- **S6** Native protocol server and client on plain noq[^noq] with per-core endpoints. Depends on S5.
- **S7** Modes a, b, c, direct and hedged reads[^hedged-read], the selection rule. Depends on S6.
- **S8** Bootstrap and first contact. Depends on S6.
- **S9** Registry and session plane. Depends on S4, S5 and S6.
- **S10** WireGuard[^wireguard]. Depends on S1.
- **S11** The gate and connection ID (CID)[^connection-id] steering. Depends on S3 and S6.
- **S12** Join code and approval. Depends on S4, S8 and S9.
- **S13** Payments and Cloudflare removal from the storage layer. Depends on S9.
- **S14** Content. Depends on S9.
- **S15** Keys. Depends on S9.
- **S16** Sync and sharing. Depends on S14 and S15.
- **S17** Teams. Depends on S15 and S16.
- **S19** `node_stats` (network, CPU, disk), rollups, fair share above 80 %, the four alerts, network headroom in the
  capacity gate. Depends on S3, S4 and S6.
- **S28** Alert delivery. Depends on S19 and S13.
- **S20** Data-path optimizations of 2.8, each behind a switch. Depends on S7 and S11.
- **S24** Storage classes. Depends on S7 and S9.
- **S25** Region replication. Depends on S16 and S24.
- **S26** Garbage. Depends on S9 and S14.
- **S27** Growth drills. Depends on S12 and S24.
- **S39** Home self-hosting (2.21). Depends on S4, S10, S12 and S24.
- **S31** Simulation and fuzzing[^fuzzing] (1.4 rules 1-3). Depends on S6.
- **S32** Limits, error classes and the node's I/O structure (1.4 rules 4-6, 10; 2.5, 2.8, 2.15). Depends on S5 and S6.
- **S33** Events and push (5.13). Depends on S9 and S16.
- **S34** Metadata group growth (2.4). Depends on S9 and S26.
- **S21** The relay (3.7). Depends on S6 and S11.
- **S22** Lab image line, flood generator, chaos[^chaos-testing] fault classes, scanner checks, benchmark harness.
  Depends on S2 and S11.
- **S23** In-kernel QUIC[^quic] research branch. Depends on S22 and comes last.
- **S37** Fair use (3.8). Depends on S9, S19 and S32.
- **S38** Capacity forecasts (4.3). Depends on S12 and S19.
- **S36** Load and noisy-neighbour[^noisy-neighbour] tests (12). Depends on S6, S31 and S32.
- **S35** QUIC between nodes, the measured alternative to WireGuard (3.6). Depends on S10 and S22.
- **S40** Metadata group safety (2.4). Depends on S9 and S31.
- **S41** Pages and crash evidence (2.3, 4.1). Depends on S13, S28 and S40.
- **S42** Cluster versions and keys (2.4, 2.11, 2.19, 2.20). Depends on S9 and S12.
- **S43** Restores and replicas (2.10, 2.17). Depends on S25 and S33.
- **S44** Ceilings (2.5, 2.15, 2.16). Depends on S26.
- **S45** The transparency log[^transparency-log] and signed operator rows (2.20, 4.1). Depends on S12 and S13.
- **S47** Privilege-escalation[^privilege-escalation] tests (12, E1-E10). Depends on S31, S9 and S17.
- **S48** Updates that survive a compromised owner (2.20). Depends on S45 and on the build rule of 2.20: every build
  runs locally first, and an image is signed only when the local build of the tag gives CI's bytes.
- **S46** Reports and erasure (3.9, 5.17). Depends on S16 and S17.

**Waves**

- **Wave A** builds S1, S5, S3 and S10 (new files), and S4 once the lanes finish.
- **Wave B** builds S2, S6, S8, S9, S31 and S32.
- **Wave C** builds S7, S11, S12, S13, S14, S15 and S40.
- **Wave D** builds S16, S17, S19, S33, S37, S38, S39, S41, S42 and S45.
- **Wave E** builds S20, S21, S24, S25, S26, S34, S36, S43, S44, S46, S47 and S48.
- **End round**: run S22, S27 and S36 at full rate and set every default from the measurements; then come S23 if
  wanted, and S35.
- **Later**:
  - the `overrides` balancer;
  - a fourth datacenter;
  - a second metadata group once a group's headroom falls below 3x (S34 builds everything it needs);
  - a locally repairable code (LRC)[^lrc] to cut inter-datacenter repair traffic (Azure's LRC);
  - placement group (PG)[^placement-group] splits if a cluster ever passes a few thousand disks.

### 11.2 Phase 2: apps layer

Phase 2 consists of the units below, in table order, each with the units it depends on (full table: tables.md, 11.2).

- **A1** The service core pattern.
- **A2** Meet service in Rust. Depends on A1 and S9.
- **A3** Mail ingress. Depends on A1 and S16.
- **A4** Mail sending relay. Depends on A1 and S9.
- **A5** Identity service. Depends on A1 and S17.
- **A6** Directory sync agent (Lightweight Directory Access Protocol (LDAP)[^ldap] and Active Directory
  (AD)[^active-directory], Google Directory, Keycloak[^keycloak] pull). Depends on A5.
- **A7** Key agent. Depends on S17.
- **A8** Chat. Depends on S16 and A2.
- **A9** Recordings, transcripts and summaries. Depends on A2 and A4.
- **A10** Calendar on spaces. Depends on S16 and A4.
- **A11** AzMail's bridge (6.12), part of AzMail on the desktop. Depends on A16.
- **A12** Optional Stalwart[^stalwart] mailbox mode for phones (labelled not end to end[^end-to-end-encryption]).
  Depends on A3.
- **A13** On-device intelligence (6.7). Depends on S14.
- **A14** `drive.azlin.io` and `mail.azlin.io` (6.11, 6.3), once azul's wasm (WebAssembly)[^webassembly] build lands.
  Depends on S16, S21, S45 and azul's wasm build.
- **A15** E-invoices[^e-invoice] (8.5).
- **A16** Mail security (6.3). Depends on A3 and A4.
- **A18** Footholds (6.12). Depends on A3, A16 and S14.
- **A19** ShareDot pages (6.13). Depends on S16, A14 and W13.
- **A17** Direct calls (6.4). Depends on A2.

### 11.3 Phase 3: AzWorkspace

Phase 3 consists of the units below, in table order, each with the units it depends on (full table: tables.md, 11.3).

- **W1** App shell (azul), step engine (plan, apply, verify, resume), keychain[^keychain] handling of tokens.
- **W2** Cloudflare provider. Depends on W1 and S13.
- **W3** Mail via Worker[^cloudflare-worker]. Depends on W2, A3 and A4.
- **W4** Mail via server. Depends on W1, A3 and A4.
- **W5** Discovery. Depends on S8.
- **W6** Management. Depends on S17 and W5.
- **W7** Enterprise policies. Depends on W1 and S17.
- **W8** Meetings step. Depends on W2 and A2.
- **W9** Identity step. Depends on W2, A5 and A6.
- **W10** Key agent and relay installs over Secure Shell (SSH)[^ssh]. Depends on W4, A7 and S21.
- **W11** The acceptance test (8.6). Depends on all units.
- **W13** White label[^white-label] (8.7). Depends on W2, A14 and S21.
- **W14** Moving in and leaving (8.3, 8.5). Depends on W1 and S16.
- **W16** The customer's domain (6.12). Depends on W2 and W15.
- **W15** Cloudflare account safety and several workspaces (8.3, 8.5). Depends on W2.

---

## 12. Measured at the end, risks

**The lab.** The lab is a `lab` image line (BPF (Berkeley Packet Filter) tools[^ebpf], `perf`[^perf], a shell,
pktgen[^pktgen]; never signed for production), two 10G machines, and QEMU[^qemu] for functional checks.
`BPF_PROG_TEST_RUN` unit-tests eXpress Data Path (XDP)[^xdp] programs without a network interface card (NIC).

**Metrics.** The measurements are:

- Gbit/s per connection and in aggregate;
- CPU per Gbit on client and node;
- softirq share[^softirq];
- p99 (99th percentile)[^percentile] 4 MiB shard commit;
- mode a/b/c times at 50 Mbit, 250 Mbit, 1 Gbit and 10 Gbit uplinks;
- drop capacity in Mpps (million packets per second) per core;
- conntrack[^conntrack] occupancy;
- the RPM (round trips per minute)[^rpm-test] test on a home line with the background controller;
- per-server disk write rate (the 1.9 GB/s estimate);
- a metadata group's requests a second and apply time per batch size (2.4);
- noq's memory per idle and per active connection at 100,000 connections on one node, which sets the connection cap
  and the buffer budget (2.5);
- UDP receive-buffer drops per core under load (2.8);
- the event feed's delay from commit to device (5.13);
- Raft[^raft] heartbeats while bulk traffic fills a link (3.6).

**On the stage-0 server**, the measurements are:

- sequential and random rates per disk;
- `fdatasync`[^fdatasync] latency per batch size on the hard disk drives (HDDs) and the solid-state drive (SSD) (and
  the Raft mirror's cost per commit);
- the drive write cache on and off;
- read-ahead 4 MiB against 128 KiB;
- pre-zeroed against fallocate'd[^fallocate] volumes;
- the upload rate at 10 Gbit/s;
- the Storage Boxes' read rate, one box and several in parallel, with the real file count and segment size and the
  copy, audit and restore sharing 10 connections a box;
- a per-disk index rebuild from the needles.

These measurements replace the estimates of 2.13, 2.15 and 2.17.

**On devices**, the measurements are:

- an iOS extension's peak memory against its limit (6.10);
- how often relay-less hole punching[^hole-punching] connects two participants directly, by network type (home NAT
  (network address translation)[^nat], carrier NAT, mobile, company firewall). This sets how many calls end with "Your
  networks don't allow a direct call" (6.4).

**Load and noisy-neighbour tests**[^noisy-neighbour] (`azctl test load`, S36). One harness runs them in three places:

- **The deterministic simulation (S31)**[^deterministic-simulation] proves the logic at full size: 100,000 devices,
  wake-up storms, the metadata group's batching, event fan-out, every fairness decision. Scale: full counts and
  simulated time (a day in minutes).
- **The local stack** is the real image in QEMU virtual machines (VMs): a small preset on the Mac, and more VMs on the
  Linux machine with Kernel-based Virtual Machine (KVM)[^kvm]. It proves the image itself under a tenant[^tenant] mix:
  queueing, fairness, limits, memory, nothing lost. Scale: every rate scaled by one factor (about 1/50 (est.)); counts
  as large as memory allows.
- **The lab's two 10G machines, then the stage-0 server before launch**, prove the absolute numbers: CPU per Gbit, the
  real HDDs, the real link. Scale: full rate, with load from two rented 10 Gbit/s machines for a day.

- **Scaling keeps the ratios.** Links, disks and every tenant's rate shrink by the same factor, while request sizes
  stay (4 MiB packs, 1 MiB shards):
  - Each VM's disks are throttled in QEMU (`throttling.bps-total`, `throttling.iops-total`) to the scaled rates of the
    burn-in's measured HDDs (2.14).
  - The store's fault layer adds an **HDD model**: one request at a time per disk, a seek for random access, transfer
    time by size. This also works for nodes run as processes.
  - Every tenant group gets its own shaped link: `tc` (netem and tbf)[^tc-netem] in network namespaces[^netns] on
    Linux, the fault proxy on the Mac.
  - CPU does not scale, so CPU numbers come only from the lab and the stage-0 server.

- **The workload is a mix file** (JSON): tenant profiles, how many of each, their arrival over a compressed day. The
  profiles are:
  - **backup**: a few huge uploads at line rate (mode b);
  - **photos**: phones uploading 3-5 MB files in bursts;
  - **developer**: many small files, frequent commits;
  - **team**: shared spaces, chat appends, many `watch` streams;
  - **link**: one public link downloaded by thousands;
  - **idle**: devices that only hold `watch` and wake each morning.
- The standard mixes are "one big and many small" (one backup tenant with half the bytes, 1,000 small tenants), "many
  medium", and "a family server" (5 devices, 1 node).

- **The noisy neighbours**, each run against a mix:
  - **L1**, a backup tenant uploading at line rate. It presses on links and disks: the fair share above 80 % (4.3),
    the per-account disk queues (2.15).
  - **L2**, 20,000 small files in one commit. It presses on the leader's batches: round robin over accounts (2.4).
  - **L3**, a storm of `head_get` and lists. It presses on reads from replicas (2.4).
  - **L4**, a chat bot appending as fast as it can. It presses on the leader's round robin over accounts (2.4).
  - **L5**, a mass delete. It presses on the delete throttle per account.
  - **L6**, 50,000 devices waking at once. It presses on handshake budgets and Retry[^quic-retry] (3.5), `resync` and
    reconciliation (5.13).
  - **L7**, a hot public link. It presses on read hotspots on one stripe's disks and on hedged reads[^hedged-read]
    (2.7).
  - **L8**, a disk dying during L1. It presses on repair within its budget while users stay served (2.13).
  - **L9**, a flood from strangers (S22's generator). It presses on the gate and the XDP drops (3.5).
  - **L10**, many clients that open streams and read slowly. It presses on streams and bytes in flight per connection,
    and on the node's connection-buffer budget (2.5).
  - **L11**, one account uploading 500 GB at line rate while 1,000 small accounts work. What it presses on: alone it
    gets the whole link; under congestion it is slowed first, and only as much as the others need (3.8).
  - **L12**, a month of growth compressed into hours. It presses on the forecasts and their alerts, up and down (4.3).

- **What passes.** A run is compared with the same mix at the same scale without the neighbour, and passes when:
  - each small tenant's p99 commit and read latency stays at most 2x its baseline, and its throughput at least 80 % of
    it (est.);
  - the neighbour is refused with the right status (`overloaded`, `retry_after`) instead of queues growing: each
    node's memory and queue lengths stay flat over the run (1.4 rule 4);
  - nothing acknowledged is lost, and every compare-and-swap (CAS)[^cas] history is linearizable[^linearizability]
    (the load generator's ledger, as in `azctl test soak`);
  - the alerts fire (`net-headroom-*`, `disk-busy-plan`), and the capacity gate closes when it should (4.3).

- **The report** (JSON, like soak's) lists each tenant class's latency and throughput, the refusals by status, each
  node's memory and queue lengths over time, and the verdict.

**Protocol logic and privilege-escalation tests**[^privilege-escalation] (`azctl test escalate`, S47). Each check is a
release gate, runs in the deterministic simulation where it can (S31), and counts a failure as MAJOR. Each check names
where the server decides, what must hold and how it is tested:

- **E1**. Where the server decides: the team log's permission check (roles, scopes, group inheritance, delegations,
  quorum; 5.9, 7.2).
  - What must hold: no entry is accepted unless its signer may sign it; a quorum counts distinct people, never one
    person's devices.
  - How it is tested: one pure function, checked against a separate reference model on random sequences of ops, group
    moves and delegations; devices run their own check, and the test runs both.
- **E2**. Where the server decides: recovery and enrollment (the paper code, two contacts, QR enrollment,
  escrow[^key-escrow] opening, the key agent's approvals, enrollment by admins; 7.4, 7.5).
  - What must hold: no key is released before its wait ends on any path; every device sees every request, and whoever
    stands higher can stop it.
  - How it is tested: every path tried before the wait is over, every pair of the order in both directions, a clock that
    jumps (refused by the Roughtime[^roughtime] check), a veto, a lost notice.
- **E3**. Where the server decides: the key agent's check of the identity provider's token[^jwt] (7.3, 7.6).
  - What must hold: only a valid token for the right user opens a share.
  - How it is tested: negative cases on top of A5's conformance matrix: wrong issuer or audience, expired, a reused
    nonce, `alg: none`, key rollover, a confused `kid`.
- **E4**. Where the server decides: restore announcements (2.17, 5.13).
  - What must hold: devices accept going back only through a restore signed by the map key.
  - How it is tested: an announcement signed by the group alone, a replayed old one, one older than a device's newest
    head.
- **E5**. Where the server decides: commands before sign-in (`hello`, `ping`, `link_resolve`, `link_login`,
  `request_upload`, enrollment, `session_refresh`; 2.5).
  - What must hold: nothing beyond the command's own effect; limits hold.
  - How it is tested: a fuzz target[^fuzzing] per command and state-machine tests: guesses counted at the first
    message, upload caps, enrollment steps out of order, a proof that was made for another connection.
- **E6**. Where the server decides: AzCtl reading `fleet`, `tele`, `bulk`, provider answers and QR codes (6.12).
  - What must hold: hostile rows cannot crash, mislead or reach the signing prompt.
  - How it is tested: fuzzed parsers; display tests with control characters, bidirectional overrides[^bidi-override]
    and huge strings.
- **E7**. Where the server decides: revocation on replicas (2.4).
  - What must hold: a revoked device gets no answer once the lag bound has passed.
  - How it is tested: a replica held behind in the simulation forwards access checks instead of answering.
- **E8**. Where the server decides: refresh races between the app and its extensions (5.3).
  - What must hold: each of them gets its credential, and none ends another; a device that was taken out gets none.
  - How it is tested: concurrent refreshes from the app, the notification and File Provider[^file-provider] extensions
    in the simulation.
- **E9**. Where the server decides: maps, voters and endpoints documents (2.11, 2.4, 4.2).
  - What must hold: two versions with one number and different content raise an alarm and neither wins; only eligible
    servers vote.
  - How it is tested: forked epochs, a promotion of a server not in `meta_eligible`, replayed and forked endpoints
    documents, each checked on every node.
- **E10**. Where the server decides: names and bytes from other people on the client (6.10, 6.12).
  - What must hold: nothing is written outside the synced folder; decoders stay inside their limits.
  - How it is tested: the sync scenarios S1-S8 and a fuzz target per decoder with time and memory limits.

**Evidence to beat**

- Userspace quinn[^quinn] reached 8.22 Gbit/s on one connection (single-core-bound; Transmission Control Protocol
  (TCP)[^tcp] 9.54) in KIT's (Karlsruhe Institute of Technology)[^kit] study.
- In-kernel QUIC[^quic] is not mainline (v14 in July 2026), and its first numbers were slower than kernel TLS
  (kTLS)[^ktls] (~3x) and TCP (>4x).
- XDP drops ~10 Mpps per core.
- The public benchmark to reproduce is Cloudwards' 5 GB Filen test (2.9).

**Kill criteria**

- An optimization that does not beat its baseline by a stated margin at equal CPU stays off (not deleted).
- Mode (c) ships only if its failure cases pass chaos[^chaos-testing].
- In-kernel QUIC continues only if it beats noq[^noq] per core.
- QUIC between nodes replaces WireGuard[^wireguard] only if an external security review finds it no weaker and it
  costs at most one more core at the bulk cap (3.6, S35).

**Risks**

- Networks that block UDP (User Datagram Protocol)[^udp] reach nothing until this is solved (open question: how the
  company relay for devices on such networks is deployed).
- Before launch, an external security audit of the whole system is commissioned and published, not only of the escrow
  cryptography.
- A bad XDP program could blackhole[^blackhole] a node; canary rollout[^canary-rollout] and automatic rollback cover
  it, and nftables[^nftables] still filters if the program fails to load.
- A metadata group that is down blocks refresh, for up to the credential lifetime; it pages `service-lost` (4.1).
- A bug in garbage collection could delete live shards everywhere; the 1 % ceiling, the quarantine and the off-site
  copy bound it (2.16, 2.17).
- At stage 1' a lost server leaves every placement group (PG)[^placement-group] at k for about 7-11 days (est.)
  (2.18); the off-site copy is the margin until stage 2.
- Calls between two networks that allow no direct connection end with a message, because no relay exists (6.4).
- One Cloudflare account carries a customer's domain, Domain Name System (DNS)[^dns], mail and single sign-on
  (SSO)[^sso]; a lock takes all of it until the runbook moves it (8.3).
- `drive.azlin.io` can still be blocklisted for abused links; it is a host apart from `azlin.io` (5.12).
- Legal orders with deadlines of hours meet a one-person operator. What covers this: the legal-address alert and the
  12-hour notice before a first terrorist-content order (3.9). Such orders are rare for an encrypted store.
- On phones, Azlin's storage is sold through the stores, which take their fee and their rules (2.4).
- Turso[^turso] caps the rows written per month; node-written rows stay per minute or rarer, and the forecast watches
  the count (4.1, 4.3).
- A metadata group's leader takes every write of its accounts. Batching gives about 10x headroom at 100,000 devices
  (est.); reads go to replicas, `watch` to home nodes, and accounts move to a new group whole (2.4). The stage-0
  measurement replaces the estimate.
- **The sync engine is the largest scope risk.** File sync across macOS, Linux and Windows, with on-demand files, is
  where competitors lost data for years, and all of it is v1. The mitigation is 6.10's harness: every scenario runs on
  every platform, Windows included, and a failing scenario blocks the release.
- Phones get background pushes only when the platform allows (5.13): files on a phone sync when the app opens;
  messages and mail are not affected.
- A leaked join code lets someone ask to join; without the operator's approval the server gets nothing.
- The voters hold the credential key; Raft is not Byzantine-tolerant[^byzantine].
- Threshold escrow and group keys are new cryptography: they need test vectors[^test-vector] and an external review
  before business launch.
- Wasm[^webassembly] CPU limits in Workers.
- The eBPF toolchain.
- GotaTun's[^gotatun] maturity.

---

## 13. References (web pages)

- Cloudflare,
  [How to drop 10 million packets per second](https://blog.cloudflare.com/how-to-drop-10-million-packets/).
- kapteko, [15 million webservers](https://kapteko.com/15-million-webservers/) (2026-11-18; partly satirical): about
  3.4 KB of kernel memory per TCP socket, the kernel stack out of memory at about 2.5 million sockets on 10 GB, smoltcp
  at about 620 B per idle server, AF_XDP close to DPDK.
- Donenfeld, [WireGuard](https://www.wireguard.com/papers/wireguard.pdf)[^wireguard] §5.3, 5.4.4, 5.4.7.
- König, Waldhorst, Zitterbart (KIT, the Karlsruhe Institute of Technology)[^kit],
  [QUIC(k) Enough in the Long Run?](https://publikationen.bibliothek.kit.edu/1000161904/152028985)[^quic].
- LWN, [QUIC for the kernel](https://lwn.net/Articles/1029851/);
  [the series at v14](https://ratatoskr.run/linux-cifs/2026/07/17265232/t).
- Post-quantum[^post-quantum] WireGuard: Mullvad,
  [quantum-resistant tunnels](https://mullvad.net/en/help/quantum-resistant-tunnels-with-wireguard),
  [ephemeral peer protocol](https://github.com/mullvad/wgephemeralpeer),
  [ML-KEM switch](https://github.com/mullvad/mullvadvpn-app/pull/6915)[^ml-kem];
  [Rosenpass](https://github.com/rosenpass/rosenpass)[^rosenpass],
  [its pentest](https://rosenpass.eu/blog/pentest_january/);
  [NetBird's deprecation](https://docs.netbird.io/client/post-quantum-cryptography);
  [BSI on Classic McEliece](https://postquantum.com/security-pqc/classic-mceliece-key-recovery-bsi/)[^classic-mceliece];
  [PQ-WireGuard](https://eprint.iacr.org/2020/379.pdf)[^eprint];
  [Revisiting PQ WireGuard](https://thomwiggers.nl/publications/pq-wireguard/);
  [PSK provisioning, ePrint 2026/2480](https://eprint.iacr.org/2026/2480).
- Mullvad, [GotaTun](https://mullvad.net/en/blog/announcing-gotatun-the-future-of-wireguard-at-mullvad-vpn)[^gotatun],
  [docs.rs/gotatun](https://docs.rs/gotatun/latest/gotatun/).
- n0, [noq](https://www.iroh.computer/blog/noq-announcement)[^noq];
  [iroh in the browser](https://docs.iroh.computer/deployment/wasm-browser-support)[^iroh].
- eBPF[^ebpf]: [bpf_crypto_decrypt](https://docs.ebpf.io/linux/kfuncs/bpf_crypto_decrypt),
  [quicpipe](https://github.com/hf/quicpipe).
- Bitwarden: [trusted devices](https://bitwarden.com/help/about-trusted-devices/),
  [Key Connector](https://bitwarden.com/help/about-key-connector/),
  [CVE-2026-60104](https://www.sentinelone.com/vulnerability-database/cve-2026-60104/)[^cve]. Proton:
  [private users](https://proton.me/support/private-users).
- Google Workspace:
  [custom SCIM (beta)](https://knowledge.workspace.google.com/admin/users/advanced/automated-user-provisioning-with-custom-scim-profiles)[^scim],
  [Directory API push](https://developers.google.com/workspace/admin/directory/v1/guides/push). Authentik
  [SCIM](https://docs.goauthentik.io/add-secure-apps/providers/scim/). Keycloak[^keycloak]
  [SCIM](https://www.keycloak.org/2026/04/scim-as-experimental-feature).
- Hardware keys: [Secure Enclave](https://www.andyibanez.com/posts/cryptokit-secure-enclave/)[^secure-enclave],
  [WWDC25 quantum-secure crypto](https://developer.apple.com/videos/play/wwdc2025/314/),
  [TPM key attestation](https://learn.microsoft.com/en-us/windows-server/identity/ad-ds/manage/component-updates/tpm-key-attestation)[^tpm],
  [Android Keystore](https://developer.android.com/privacy-and-security/keystore).
- Transport inspection[^tls-inspection]:
  [Microsoft 365 network principles](https://learn.microsoft.com/en-us/microsoft-365/enterprise/microsoft-365-network-connectivity-principles?view=o365-worldwide),
  [Zscaler certificate pinning](https://help.zscaler.com/zia/certificate-pinning-and-ssl-inspection),
  [Palo Alto decryption exclusions](https://docs.paloaltonetworks.com/network-security/decryption/administration/decryption-exclusions/palo-alto-networks-predefined-decryption-exclusions),
  [CISA](https://www.cisa.gov/news-events/alerts/2017/03/16/https-interception-weakens-tls-security),
  [NDSS 2017](https://zakird.com/papers/https_interception.pdf),
  [Zscaler QUIC](https://help.zscaler.com/zia/managing-quic-protocol),
  [Palo Alto QUIC](https://knowledgebase.paloaltonetworks.com/KCSArticleDetail?id=kA10g000000ClarCAC).
- Runtimes:
  [Workers TCP sockets](https://developers.cloudflare.com/workers/runtime-apis/tcp-sockets/)[^cloudflare-worker][^tcp],
  [Workers WebSockets](https://developers.cloudflare.com/workers/runtime-apis/websockets/),
  [workerd UDP draft #8140](https://github.com/cloudflare/workerd/pull/8140)[^udp],
  [workers-rs email #715](https://github.com/cloudflare/workers-rs/pull/715),
  [Containers outbound](https://developers.cloudflare.com/containers/platform-details/outbound-traffic/),
  [Containers pricing](https://developers.cloudflare.com/containers/platform/pricing/),
  [Cloudflare TURN](https://developers.cloudflare.com/realtime/turn/what-is-turn/)[^turn],
  [Wasmer Edge modes](https://docs.wasmer.io/edge/learn/deployment-modes/),
  [Akamai Functions limits](https://techdocs.akamai.com/akamai-functions/docs/quotas-and-limits),
  [wasmCloud #5646](https://github.com/wasmCloud/wasmCloud/pull/5646),
  [Fly.io UDP](https://docs.fly.io/networking/udp-and-tcp),
  [Cloud Run security](https://docs.cloud.google.com/run/docs/securing/security),
  [Cloudflare Email Service limits](https://developers.cloudflare.com/email-service/platform/limits/).
- Identity market: [SSOJet 2026](https://ssojet.com/research-reports/enterprise-sso-adoption-2026/).
- Engineering and events (from memory, to check): TigerBeetle, *The Fastest Object Storage Client in the World* (talk)
  and `docs/TIGER_STYLE.md` in the tigerbeetle repository; Google, *Learnings from kCTF VRP's 42 Linux kernel exploits
  submissions* (2023, io_uring[^io-uring]); Apple, *Pushing background updates to your app*; Firebase, *Android
  message priority*; Meyer, *Range-Based Set Reconciliation*[^range-based-set-reconciliation] (2022), as used by
  iroh's document sync.
- RFCs (from memory): 9000 §8.1, §14.1; 9298 (CONNECT-UDP[^connect-udp]); 9458 (OHTTP[^ohttp]); 8949 §4.2
  (deterministic CBOR[^cbor]); 2033 (LMTP[^lmtp]); 5545, 5546, 6047 (iCalendar, iTIP, iMIP[^icalendar]).

---

## 14. Earlier decisions this document builds on

The project's decision register gives each decision a D-number. The decisions this document builds on are in force as
written in the register, whose entries are listed with their D-numbers in tables.md, section 14.
The register entries that this document replaces are to be marked so in `iso/STATUS.md`'s register.

---

## Footnotes

Each footnote explains a technical term in general terms; a sentence that starts with "Here:" says what the term does in
this design.

[^0-rtt]: 0-RTT (zero round-trip time) resumption lets a client that has connected to a server before send application
    data in the first packets of a new connection, without waiting for the handshake to finish. It saves one round
    trip, but an attacker can record and replay such early data, so it is safe only for requests that can be repeated
    without harm. Here: 0-RTT is meant for shard writes, because a repeated shard write is harmless (2.5).

[^abac]: Attribute-based access control (ABAC) decides each access request by evaluating rules over attributes of the
    user, the resource and the situation, such as the device's state, the location or the time of day. It is more
    flexible than role-based access control and also more complex to build and operate.

[^acme]: ACME (Automatic Certificate Management Environment) is the protocol with which a server proves that it controls
    a domain name and then obtains a TLS certificate from a certificate authority automatically. One kind of proof is a
    challenge that is answered with a DNS record.

[^active-directory]: Active Directory (AD) is Microsoft's directory service. Companies use it to keep the central list
    of their users, groups and computers and to sign users in on the company network.

[^actor]: In the actor model, an actor is a component that owns its state exclusively and communicates with the rest of
    the program only by sending and receiving messages. This avoids problems caused by several threads changing the
    same data at once.

[^aead]: Authenticated encryption with associated data (AEAD) is encryption that also detects tampering: the data is
    encrypted and given an authentication tag, and decryption fails if the ciphertext or the associated data was
    changed. The associated data is extra information that is not encrypted but is bound to the ciphertext, such as an
    identifier or a context label, so a ciphertext cannot be moved to another context unnoticed.

[^aes-256-gcm]: AES-256-GCM is an authenticated encryption algorithm: it encrypts data with a 256-bit key and also
    produces a tag that shows whether the data was changed afterwards. Systems use it because it protects secrecy and
    integrity in one step and is fast on common hardware. Here: the AZD1 "drop key" combines X25519, HKDF and
    AES-256-GCM (6.3).

[^aes-gcm]: AES-128-GCM is an authenticated-encryption method: AES with a 128-bit key encrypts the data, and the GCM
    mode adds a tag that reveals any change to the data. It is one of the standard cipher choices of TLS and QUIC, and
    it is fast on processors that have AES hardware instructions.

[^af-xdp]: AF_XDP is a Linux socket type that delivers network packets from the network card's driver straight into
    memory shared with a program, skipping most of the kernel's network stack. It is a form of kernel bypass for very
    high packet rates.

[^after-first-unlock]: On Apple's operating systems a keychain item has an accessibility class. "After first unlock"
    means the item can be read once the user has unlocked the device after it started, and stays readable while the
    device is locked afterwards. "This device only" means the item is not copied to backups or to other devices. Here:
    phones keep keys in this class so that the app's extensions can use them while the phone is locked.

[^age]: age is a file-encryption tool and format that encrypts data to one or more public-key recipients. Only the
    holder of a matching private key, called an identity, can decrypt it. Here: the control-database exports are
    encrypted to the operator's age recipients, and a printed age identity is part of the way back to the secrets repo.

[^agpl]: The AGPL-3.0 (GNU Affero General Public License, version 3) is a copyleft open-source licence: a program
    derived from AGPL software must be offered under the same licence. Its network clause also requires that a changed
    version, when users use it over a network, makes its source code available to those users. Here: Stalwart is used
    unmodified, and `azlin-deliver` is a separate process so that Azlin's code stays outside Stalwart's AGPL licence
    (6.3).

[^ahci]: AHCI (Advanced Host Controller Interface) is the standard interface through which an operating system talks to
    SATA disk controllers. Because most operating systems ship a driver for it, SATA disks work without a
    vendor-specific driver.

[^alternate-data-stream]: An alternate data stream is an extra named stream of data that the Windows file system NTFS
    can attach to a file besides its normal content. It is addressed with a colon in the name: `a.txt:s` is the stream
    `s` of the file `a.txt`. A program that does not refuse such names can write to a stream without noticing. Here:
    names of the form `file:stream` are refused on Windows (S8).

[^ao-hgb]: AO is the German fiscal code (Abgabenordnung) and HGB the German commercial code (Handelsgesetzbuch). Both
    contain rules on how long accounting records and business documents must be kept.

[^apfs]: APFS (Apple File System) is the file system of macOS and iOS. On macOS its volumes are usually
    case-insensitive: names that differ only in upper and lower case count as the same name.

[^api-token]: An API token is a secret string that a program presents to a service's programming interface (API) instead
    of a password. It can be limited to certain permissions (scopes) and revoked on its own.

[^apns]: The Apple Push Notification service (APNs) is Apple's service for delivering notifications to apps on iPhones,
    iPads and other Apple devices, including when the app is not running. Only the app's publisher can send through it,
    using credentials that belong to the app.

[^apns-fcm]: APNs (Apple Push Notification service) and FCM (Firebase Cloud Messaging) are the delivery services of
    Apple and Google through which a server can send a push notification to an iPhone or an Android phone.

[^app-extension]: An app extension is a small separate program shipped inside an app, which the operating system starts
    on its own to do one job, such as showing notifications, sharing a file or providing files to the system. Because
    the system runs it apart from the app, it has tight limits of its own, for example on memory.

[^appconfig]: AppConfig (managed app configuration) is the mechanism with which a device-management system sends
    settings to an app on iOS and Android, so that an administrator can configure the app without touching the device.

[^append-log]: An append log is a log to which records are only added at the end and are not changed afterwards; readers
    replay it in order. Systems use it for streams that grow continuously and must keep their order, such as chat
    messages or audit entries. Here: chat, audit and mail markers are kept in append logs of sealed records (6.1).

[^arc]: ARC (Authenticated Received Chain) lets a mail server that forwards or changes a message record the SPF, DKIM
    and DMARC results it saw and sign that record, so that the next receiver can still trust the original checks.

[^argon2id]: Argon2id is a password-hashing function that turns a passphrase into an encryption key. It is deliberately
    slow and memory-hungry, so guessing many passphrases on specialised hardware is expensive. Systems use it to derive
    a key from a secret that a human chose.

[^argv]: argv is the list of command-line arguments with which a program is started. On most systems other users and
    tools can read the arguments of a running program, so a secret passed there can leak.

[^asc-file]: An `.asc` file is the text form (ASCII armor) of an OpenPGP key or message: the binary data is written as
    printable characters, so that it can be pasted into an email or saved as a small text file. Here: dragging a `.asc`
    file onto a contact imports the person's key (6.3).

[^assertion]: An invariant is a condition that must always be true in a correct program. An assertion is a check placed
    in the code that stops the program when such a condition is found to be false, instead of letting it continue in a
    wrong state.

[^ata]: ATA is the command set that SATA hard disks and SSDs understand. Its IDENTIFY command makes a disk report its
    model, serial number, firmware version and capabilities, for example whether it supports TRIM. Here: `smart.rs`
    needs IDENTIFY for the model, serial, firmware, TRIM support and rotation rate.

[^ata-pass-through]: ATA is the command set that SATA disks understand. With pass-through, the operating system sends
    these commands, for example "flush the write cache" or a request for SMART health data, straight to the disk instead
    of through a RAID layer that would hide them.

[^atomic-counter]: An atomic counter is a number in memory that several threads can change safely at the same time
    without taking a lock, using special processor instructions. Because reading and updating it costs very little,
    it suits measurements on busy code paths. Here: the endpoint's and the store's counters are atomics in memory
    (4.3).

[^atomic-rename]: On a Unix-like file system, renaming a file to a name on the same file system replaces the target in
    one step: other programs see either the old file or the new one, never a mix. Programs therefore write a new version
    to a temporary file and rename it into place, so that a crash never leaves a half-written file.

[^attestation]: Key attestation is a statement, signed by a trusted party such as the hardware maker or a
    device-management system, that a key lives in a particular kind of hardware or on a particular managed device. A
    system uses it to decide whether to trust a key, or to encrypt something only to a key that has such a proof.

[^authentik]: Authentik is an open-source identity provider that companies can run themselves to sign users in to
    their applications.

[^autocrypt]: Autocrypt is a convention for email encryption without a key server: a mail program adds its user's public
    key and a preference to a header of each outgoing message, and other Autocrypt programs store the key and use it to
    encrypt replies automatically. Here: outgoing mail carries the Autocrypt header (6.3).

[^autounattend]: `autounattend.xml` is the answer file that Windows Setup reads so that Windows can be installed without
    asking any questions.

[^avfoundation]: AVFoundation is Apple's framework for playing, capturing, editing and decoding audio and video on
    macOS and iOS.

[^avx-512]: AVX-512 is a set of x86 processor instructions that work on 512 bits, 64 bytes, at a time. Hashing and
    erasure-coding code can use them to process much more data per instruction.

[^aws-lc-rs]: aws-lc-rs is a Rust library that wraps AWS-LC, a cryptography library maintained by Amazon Web Services.
    Rust programs use it as the cryptographic provider for other libraries, for example for rustls. Here: rustls uses it
    without its `prefer-post-quantum` feature, so X25519MLKEM768 is the last group it offers, and it does not build for
    wasm32.

[^backfill]: Backfill is the background copying of existing data onto a disk or node so that it holds the data that the
    current layout assigns to it, for example after the disk was added.

[^background-processing-task]: On iOS, a background processing task is work that the system schedules at a moment of its
    own choosing, typically when the device is idle and charging, even if the app is not open. Here: overnight uploads
    while the phone charges use it.

[^background-urlsession]: On iOS, a background URLSession hands uploads and downloads to the operating system, which
    continues them while the app is not running. It carries HTTP and HTTPS transfers only.

[^bare-metal]: A bare-metal server is a physical machine on which a program runs directly, as opposed to a virtual
    machine that shares a physical machine with others. Here: a bare-metal server and a Worker share the same service
    code (6.2).

[^base32]: Base32 writes binary data as text with 32 letters and digits. It makes ids easy to copy and safe to use in
    file names and addresses.

[^base64url]: Base64url writes binary data as text with 64 characters: letters, digits, "-" and "_". The result can be
    used inside URLs, file names and command lines without escaping. Here: `azlin.node=` carries `node.json` compressed
    and base64url-encoded (2.2).

[^bbr]: BBR (Bottleneck Bandwidth and Round-trip propagation time) is a TCP congestion-control algorithm developed at
    Google. It sets its sending rate from the measured bandwidth and round-trip time instead of from packet loss, which
    suits fast, long-distance links.

[^bdp]: The bandwidth-delay product (BDP) of a network path is its bandwidth multiplied by its round-trip time. It is
    the amount of data that is in flight when the path is exactly full, so a sender needs a window at least that large
    to use the whole path. A "long, fat" path is one with a large BDP, that is, high bandwidth and long delay.

[^bearer-secret]: A bearer secret is a secret that works for whoever holds it: the system asks for no further proof of
    who the holder is. Addresses that carry a secret, such as invitation or download links, are typical examples, so
    anyone who obtains the address can use it. Here: mailed invites, requests and capability grants are bearer secrets
    (5.11, 5.12, 5.15).

[^bearer-token]: A bearer token is a credential that a server accepts from whoever presents it, without any further
    proof of identity. Whoever obtains the token can use it, so it must be kept secret.

[^bidi-override]: Unicode contains control characters that change the direction in which text is displayed, for
    example to show right-to-left scripts. Attackers can misuse these bidirectional override characters to make a name
    look different from the bytes it really contains, such as a file name that seems to end in a harmless extension.

[^bind-mount]: A bind mount makes an existing folder visible at a second place in the file tree, so the same files can
    be reached by two paths. Such a mount can sit on the same file system as its surroundings, so comparing device
    numbers (`st_dev`) does not always reveal it; the system's mount table does.

[^binomial-coefficient]: The binomial coefficient C(n, k) is the number of ways to choose k items out of n when the
    order does not matter. A ratio of two such counts gives the share of all possible choices that have a given
    property. Here: C(9,3)/C(12,6) is about 9 %, the share of placement groups, each using 6 of the 12 disks, that
    contain three given disks.

[^bka]: The BKA (Bundeskriminalamt) is the German federal criminal police office.

[^black-box-test]: A black-box test checks a program only from the outside, through its public interface: it sends
    requests and compares the answers, without looking at the code inside. Systems use black-box tests to check that
    several implementations of one interface behave the same.

[^blackhole]: To blackhole traffic means to drop it silently, so that the sender never gets an answer. A faulty filter
    on a machine can blackhole all of that machine's traffic.

[^blake2s]: BLAKE2s is a fast cryptographic hash function from the BLAKE2 family, designed for 8- to 32-bit processors.
    It has a keyed mode in which it works as a message authentication code.

[^blake3]: BLAKE3 is a fast cryptographic hash function: it turns any data into a short fixed-size fingerprint. It also
    has a keyed mode, where the fingerprint depends on a secret key, and a key-derivation mode (`derive_key`), where a
    context string and an input give independent keys. Systems use it to identify data, check integrity and derive keys.

[^blind-signature]: A blind signature lets a signer sign a message without seeing its content. The signer can later
    recognise a signature as its own, but cannot tell which signing request it came from. Systems use blind signatures
    to issue anonymous tokens, so that whoever redeems a token cannot be linked to whoever obtained it. Here: blind
    tokens keep a payer unlinkable from an account (5.15).

[^bloom-filter]: A Bloom filter is a compact data structure that tells whether an item is in a large set. It may wrongly
    say yes for an item that is not in the set, but it never says no for an item that is. Systems use it to test
    membership without storing the whole set. Here: each week the metadata group sends every disk a Bloom filter of the
    live stripe ids per placement group, and the disk drops the shards that are not in it.

[^bonjour]: Bonjour is Apple's implementation of zero-configuration networking: devices announce and find services on
    the local network by name, using multicast DNS. Programs on Apple systems use it through system interfaces such as
    `NWBrowser`.

[^booter]: A booter (also called a stresser) is a paid service that sells DDoS attacks to anyone, usually for a small
    fee.

[^bounce]: A bounce is the automatic message that a mail system sends back to the sender when it cannot deliver a
    message and gives up. A temporary failure is different: the sender's server keeps the message and tries again later.
    Here: when storage cannot take a message, the sender must retry and must never get a bounce (6.3).

[^break-glass]: A break-glass procedure is an emergency action that bypasses the normal safeguards when the normal path
    cannot work. It is meant to be used rarely and only after extra confirmation. Here: `azctl meta recover` is the
    break-glass command for a metadata group that has lost its majority (2.4).

[^btrfs]: Btrfs is a Linux file system with snapshots and checksums.

[^bucket]: A bucket is a named container for objects in an object store, such as Amazon S3. Each object is stored and
    found by its key (its name) inside a bucket. Here: one bucket per region, and each space uses the prefix
    `s/<space>/` inside the account's bucket.

[^bufferbloat]: Bufferbloat is the extra delay that builds up when network equipment, such as a home router, keeps large
    queues. When a line is saturated, packets wait in the queue, and the round-trip time of every connection on the line
    grows from milliseconds to hundreds of milliseconds or more. Interactive traffic such as video calls then suffers
    while a large upload runs.

[^burn-in]: Burn-in is a period of heavy testing of new hardware before it goes into service: it runs under full load
    for days so that parts that are going to fail early fail while they hold no data. Here: AzCtl lets the operator skip
    burn-in or run a full one when marking disks ready (2.21, 2.14).

[^byzantine]: A Byzantine fault is a failure in which a component does not simply stop but behaves arbitrarily or
    maliciously, for example by sending conflicting answers to different peers. A protocol is Byzantine-tolerant if it
    keeps working correctly despite some such components; Raft is designed only for servers that fail by stopping.

[^caldav]: CalDAV is a standard protocol, an extension of WebDAV, with which calendar programs read and change calendars
    kept on a server. A calendar program that speaks CalDAV can work with any server that supports it.

[^canary-account]: A canary is a test account or probe that regularly does what a real user does, so that a failure
    shows up before real users notice it. Here: refreshes failing for the canary account are one sign of
    `service-lost` (4.1).

[^canary-rollout]: A canary rollout releases a new version to a small share of the machines first and watches for
    errors before it goes to all of them. If the canary machines show problems, the rollout stops.

[^capability]: In security, a capability is a token, or a signed statement, that gives whoever holds it one specific
    right, for example to read one object. Access is granted by handing out the capability instead of listing the
    person in an access list. Systems use capabilities to give narrow rights without keeping a central list of who may
    do what.

[^carddav]: CardDAV is a standard protocol, an extension of WebDAV, with which programs read and change contacts
    (address books) kept on a server. A contacts program that speaks CardDAV can work with any server that supports it.

[^cargo-deny]: cargo-deny is a tool for Rust projects that checks their dependencies against a policy file named
    `deny.toml`: allowed licenses, known security advisories, banned crates and allowed sources. It can fail a build
    when a dependency breaks the policy.

[^cargo-vet]: cargo-vet is a tool for Rust projects that records which people have audited which versions of third-party
    libraries (crates), so a project can require that every dependency has been reviewed.

[^cas]: Compare-and-swap (CAS) is an operation that changes a value only if it still equals the value the caller last
    saw, and fails otherwise. It lets several writers update shared data safely without locks, because a writer that
    lost the race has to read again and retry. Here: a space's metadata repository is updated by compare-and-swap,
    with the verb `head_set`.

[^casa]: CASA (Cloud Application Security Assessment) is a framework for security reviews of applications. Google asks
    applications that use its most sensitive permissions (restricted scopes) to pass such a review.

[^case-folding]: Case folding means comparing names while ignoring the difference between upper and lower case, as some
    file systems do. Two names that differ only in case then count as the same name.

[^cbor]: CBOR (Concise Binary Object Representation) is a compact binary data format, similar in spirit to JSON but
    smaller and able to carry raw bytes. RFC 8949 defines it, including rules for a deterministic encoding in which
    every value has exactly one byte representation. Systems use a deterministic encoding when the bytes themselves are
    hashed or signed.

[^cdn]: A content delivery network (CDN) is a network of servers that stores copies of files close to users and
    delivers them quickly. Using a link as a CDN means using it to serve files to a large audience.

[^certificate-authority]: A certificate authority (CA) is an organization that signs certificates to vouch that a public
    key belongs to a given domain name. Browsers and other clients trust the CAs on their list.

[^certificate-pinning]: Pinning means that a client accepts only a specific, expected certificate or public key for
    a server, instead of any certificate that a trusted authority has signed. A gateway that inspects encrypted
    traffic presents a certificate of its own, so a pinned connection through it fails. Here: clients keep pinning
    (3.7).

[^cgnat]: Carrier-grade NAT (CGNAT) means that an internet provider shares one public IPv4 address among many customers,
    so a customer's router has no public address of its own and cannot receive connections from outside by forwarding a
    port. DS-Lite is a variant in which the customer's IPv4 traffic is tunnelled through the provider's IPv6 network to
    such a shared address. Here: on such lines a home node is reachable from outside only over IPv6 (2.21).

[^chacha20-poly1305]: ChaCha20-Poly1305 is an authenticated encryption cipher: ChaCha20 encrypts the data and Poly1305
    adds a tag that reveals any change. It is fast in software without special hardware, and WireGuard uses it for the
    data it carries.

[^chaos-testing]: Chaos testing deliberately breaks parts of a running system, for example by killing processes or
    cutting the network, to check that it keeps working and recovers. Teams use it to find weaknesses before real
    failures do.

[^ci]: Continuous integration (CI) is an automated system that builds the software and runs its tests every time the
    code changes.

[^cii]: UN/CEFACT CII (Cross Industry Invoice) is an XML format for invoices that is defined by UN/CEFACT, the United
    Nations body for trade facilitation standards. It is one of the syntaxes that can carry an EN 16931 invoice.

[^ciphertext]: Ciphertext is data after encryption: only someone who has the key can read it. Plaintext is the readable
    original. Here: the servers hold ciphertext only (2.10).

[^circuit-breaker]: A circuit breaker is a safety mechanism that stops an automatic action when it looks dangerous,
    instead of letting it continue, until a person or a condition allows it again. The name comes from the electrical
    device. Here: a deletion plan that crosses the limits of D1 is held for the user.

[^classic-mceliece]: Classic McEliece is a post-quantum key-encapsulation scheme based on error-correcting codes,
    designed to resist attacks by quantum computers. Its public keys are very large.

[^clip]: CLIP and SigLIP are families of neural-network models that map images and short texts to embeddings in one
    shared space, so that a text query can be matched to pictures by comparing the numbers. Here: the image-embedding
    extractor is from the CLIP/SigLIP family (6.7).

[^cloud-files]: Windows Cloud Files is the Windows interface that lets a sync program show placeholder files in an
    ordinary folder and fetch their content when an application opens them.

[^cloudflare]: Cloudflare is a company that provides internet infrastructure services, among them domain registration,
    DNS hosting, email routing and a platform for running small programs close to users.

[^cloudflare-d1]: D1 is Cloudflare's database service for Workers. It is managed by Cloudflare and uses SQL.

[^cloudflare-worker]: A Cloudflare Worker is a small program that runs on Cloudflare's servers and reacts to web
    requests or to other events, such as an incoming email, so that its owner does not need to run a server.

[^cmr]: CMR (conventional magnetic recording) is the normal way a hard disk writes data: the tracks do not overlap. It
    is the opposite of SMR (shingled magnetic recording), where tracks overlap and sustained writes become slower.

[^co-membership-graph]: A co-membership graph links people who are members of the same group, room or meeting. A service
    that could build it would learn who meets whom, even without seeing any content. Here: device keys are per room, so
    a public meet service cannot build one (6.4).

[^codec]: A codec is code that converts data between a structured form and a sequence of bytes. A pure codec has no
    side effects: it reads its input and returns its output and does nothing else.

[^codeword]: In coding theory, a codeword is one complete encoded unit: the original data together with its added
    redundancy. Here: the codeword audit reads all shards of a sample of stripes, decodes them and compares the result
    with the stripe's BLAKE3.

[^colocation]: Colocation means renting space, power and network connectivity in a data center for hardware that the
    renter owns.

[^compaction]: Compaction rewrites stored data to reclaim the space that deleted or outdated entries take and to keep
    the data in fewer, larger pieces.

[^conditional-access]: Conditional access is a feature of identity providers: at each sign-in the provider decides
    whether to allow it, ask for more proof such as multi-factor authentication, or deny it, depending on conditions
    such as the device's compliance state, the location and the assessed risk.

[^conformance-suite]: A conformance suite is a set of tests that every implementation of an interface must pass, to show
    that all of them follow the same rules. Here: one conformance suite runs against every adapter (6.2).

[^confusable-characters]: Confusable characters are different Unicode characters that look the same or nearly the
    same, such as a Cyrillic "a" and a Latin "a". Attackers use them to build domain names and file names that look
    like trusted ones.

[^congestion-control]: Congestion control is the part of a transport protocol that decides how fast to send so that the
    network is not overloaded. Loss-based algorithms speed up until packets are lost. Delay-based algorithms slow down
    when the measured delay rises, so that queues stay short.

[^congestion-controller]: A congestion controller is the part of a transport protocol that decides how fast to send so
    that the network is not overloaded. Different controllers trade throughput against delay and fairness; a scavenger
    controller yields to other traffic and uses only spare capacity.

[^connect-udp]: CONNECT-UDP, defined in RFC 9298, is a way to ask an HTTP proxy to forward UDP packets for a client;
    the packets travel inside an HTTP connection. It lets UDP-based protocols such as QUIC pass through proxies.

[^connection-id]: A connection ID (CID) is an identifier that QUIC puts in each packet, so that the receiving side can
    find the right connection even when the sender's network address changes. The receiving side chooses the IDs it
    issues, so it can encode routing information in them. Here: a server-issued connection ID carries a worker id that
    steers packets to the right core (3.5).

[^conntrack]: Connection tracking (conntrack) is the part of the Linux firewall that keeps a table entry for every
    network flow it has seen, so that it can recognise replies and apply rules per connection. A full table costs
    memory and CPU, and a flood of new flows can exhaust it.

[^content-defined-chunking]: Content-defined chunking cuts a file into pieces at boundaries chosen by the file's own
    bytes (using a rolling hash) instead of at fixed offsets. When bytes are inserted or removed, only the pieces near
    the change differ, so a sync program can store or send just those pieces. Here: a chunk is such a piece of a file,
    ~1 MiB on average (1.3).

[^content-security-policy]: A Content-Security-Policy (CSP) is a set of rules that a website sends in an HTTP header
    to tell the browser which sources of scripts, connections and other content the page may use. For example,
    `connect-src` limits where the page may open connections, and leaving out inline scripts blocks script written
    directly into the page. It limits the damage that injected code can do.

[^continued-processing-task]: On iOS, a continued processing task lets work that the user started in the app keep
    running for a while after the app leaves the screen. Here: it continues a "Back up now" session that the user
    starts.

[^continuous-integration]: Continuous integration (CI) is an automated service that builds and tests a project's code on
    every change, on machines it provides, called runners.

[^control-plane]: The control plane of a system is the part that configures and coordinates it, for example which
    machines belong to it and what each may do. It is distinguished from the data plane, which carries the user's own
    data. Here: the diagram in section 1 lists the control plane as 8 databases, payments and AzCtl.

[^controller-processor]: Under data-protection law, the controller decides why and how personal data is processed. A
    processor handles the data on the controller's behalf and only on its instructions, under a written agreement.

[^cors]: Cross-Origin Resource Sharing (CORS) is the rule set with which a web server tells browsers which other
    websites' scripts may read its responses. Without matching CORS headers, a browser does not let a page from
    another origin read the answer.

[^cover-traffic]: Cover traffic is dummy network traffic sent on purpose so that an observer cannot tell when real
    traffic happens. It costs bandwidth, so it is used only when hiding timing matters more than that cost.

[^cpu-architectures]: x86_64 is the 64-bit architecture of most Intel and AMD processors. aarch64 is the 64-bit ARM
    architecture used in phones and in recent Apple computers. wasm32 is 32-bit WebAssembly, a portable code format that
    runs in browsers and other runtimes.

[^cpu-microcode]: CPU microcode is low-level firmware inside a processor that the CPU maker can update to fix errors and
    security flaws. The operating system or the boot firmware loads the update when the machine starts.

[^cpu-mitigations]: KPTI (kernel page-table isolation) and retpolines are Linux kernel defences against attacks that
    exploit the speculative execution of CPUs, such as Meltdown and Spectre. They make the kernel slower, especially for
    work that crosses between programs and the kernel.

[^crate]: A crate is a package of Rust code, the unit in which Rust libraries are published and used. A project lists
    the crates it depends on, and the package manager fetches them.

[^crates-io]: crates.io is the public package registry for Rust libraries, which are called crates. A project
    publishes a crate there so that other projects can depend on it.

[^crc32c]: CRC32C is a 32-bit cyclic redundancy check: a fast checksum that detects accidental changes to data, such as
    bit errors. It is not meant to stop deliberate tampering. Here: the last field of the needle header is a CRC32C.

[^crush]: Ceph is an open-source distributed storage system. CRUSH (Controlled Replication Under Scalable Hashing) is
    its placement algorithm: it computes from the name of an object and a description of the cluster which disks hold
    the object, so that no central lookup table is needed. Here: a shard's disks are computed from the signed map, not
    looked up (2.10).

[^crypto-shredding]: Crypto-shredding makes encrypted data unreadable by destroying the key that encrypts it. Every copy
    of the data, including copies in backups, becomes useless at once, without finding and deleting each copy.

[^cryptokey-routing]: Cryptokey routing is how WireGuard ties keys to addresses: each peer's public key is bound to a
    list of allowed IP addresses, and a packet is accepted only if it was authenticated by the key whose list contains
    the packet's source address.

[^csam]: CSAM stands for child sexual abuse material, which is illegal almost everywhere.

[^ctime]: On Unix-like systems, ctime is the change time of a file: the last time its data or its metadata (such as its
    name or permissions) changed. Ordinary programs cannot set it to an earlier value, unlike the modification time
    (mtime).

[^cve]: A CVE (Common Vulnerabilities and Exposures) identifier is the standard public name of one known security
    vulnerability, used to refer to it in advisories and databases.

[^dane]: DANE (DNS-based Authentication of Named Entities) lets a domain publish in DNS, signed with DNSSEC, which TLS
    certificate or key its mail server must present, so that senders can check the server without relying only on
    certificate authorities. Here: DANE is kept where the DNS provider supports DNSSEC (6.3).

[^data-residency]: Data residency means that data is stored in a chosen region or country, for example to meet legal or
    contractual requirements. Systems offer it as a setting on an account or project. Here: `region` on an account and
    on a space, with one bucket per region.

[^database-transaction]: A database transaction groups several changes so that either all of them take effect or none
    does. If something fails before the transaction is committed, the database rolls it back and the changes
    disappear. Here: one SQLite transaction covers each applied batch in the metadata group (2.4).

[^ddos]: A distributed denial-of-service (DDoS) attack sends so much traffic from many machines at once that the target
    can no longer serve its real users. The size of an attack is usually given in bits per second or packets per second.

[^ddos-scrubbing]: DDoS scrubbing is a service of a hosting or network provider that sends traffic through filters,
    which remove attack traffic before it reaches the customer's server.

[^debounce]: To debounce is to wait a short time after an event and to merge the events that arrive in that time into
    one action. Here: commits are debounced a few seconds, so rapid changes do not each produce a commit (5.15).

[^decompression-bomb]: A decompression bomb is a small compressed file that expands to an enormous size when it is
    unpacked and can exhaust a program's memory or disk. Programs defend against it by stopping at a size limit.

[^deduplication]: Deduplication stores identical data only once, however many times it appears. In storage systems it
    saves space and upload time, because data that is already stored does not need to be sent again. Here: equal chunks
    in one space are stored once, found by a lookup in the chunk index.

[^deficit-round-robin]: Deficit round robin is a scheduling method that serves several queues in turn. Each queue
    may use a fixed amount of work per turn, and what it leaves unused is added to its allowance for the next turn,
    so queues are served fairly even when their requests differ in size. Here: each disk's actor divides the disk
    among accounts this way (3.8).

[^delta-sync]: Delta sync transfers only the parts of a file that changed instead of the whole file. Block-level delta
    sync finds the changed parts by comparing the file block by block.

[^deterministic-simulation]: In deterministic simulation testing, a program runs against a simulated network, disk and
    clock whose behavior comes from a pseudo-random number generator started from a seed. Because the same seed always
    produces the same run, a failure found by a test can be replayed exactly to debug it. Here: tests pass a simulated
    interface driven by a seeded generator (1.4 rule 1).

[^dhcp]: The Dynamic Host Configuration Protocol (DHCP) is how a computer that joins a network gets its network address
    and other settings, such as the default gateway, from a server on that network.

[^digital-signature]: A digital signature is a short piece of data that a person or program computes from a message with
    a private key. Anyone who has the matching public key can check that the message came from the holder of the private
    key and was not changed afterwards. Systems use signatures to prove who authorized something without sharing a
    secret. Here: authority is a signature, never a row (1.2).

[^directory-sync-agent]: A company directory is the central list of the company's people and groups, usually kept in a
    system such as LDAP or Microsoft Active Directory. A directory sync agent is a small program that reads that list
    and passes its changes on to another system.

[^dirty-pages]: Linux keeps data that programs have written in memory as "dirty pages" and writes it to disk a little
    later. The setting `vm.dirty_background_bytes` limits how much dirty data may pile up before the kernel starts
    writing it in the background, and `vm.dirty_bytes` limits how much may pile up before the programs that produce it
    have to write it out themselves. `sync_file_range` asks the kernel to start writing out, or to wait for, a byte
    range of one file.

[^dkim]: DKIM (DomainKeys Identified Mail) lets a sending mail system sign each outgoing message with a private key. The
    matching public key is published in the domain's DNS, so receivers can check that the message came from the domain
    and was not changed on the way.

[^dkim-selector]: A DKIM selector is a name chosen by the domain that, together with the domain name, tells receivers
    where to find a public DKIM key in DNS. A domain can publish several keys under different selectors, so that a key
    can be replaced without a break in service. Here: on the Stalwart path the relay rotates its DKIM keys on a
    schedule, with unique selectors (6.3).

[^dmarc]: DMARC (Domain-based Message Authentication, Reporting and Conformance) is a DNS record in which a domain tells
    receivers what to do with mail that fails the SPF and DKIM checks and where to send reports about it.

[^dmi]: DMI (Desktop Management Interface, today delivered as SMBIOS data) is the description of a computer's hardware
    that its firmware provides, such as the manufacturer, the model and the serial number.

[^dns]: The Domain Name System (DNS) is the internet's naming service: it translates the name of a computer or service
    into the numeric network address that programs connect to. Each answer carries a time to live (TTL) that says how
    long it may be cached.

[^dns-rebinding]: DNS rebinding is an attack in which a hostile website's domain name is made to point at an address
    on the victim's own machine or network, so that the page's script can talk to services that listen only locally. A
    service can defend itself by accepting only the host names it expects in the HTTP `Host` header.

[^dns-txt]: A TXT record is a type of DNS record that holds free text. Services use it to publish small pieces of data,
    such as a public key, under a domain name.

[^dns-zone]: A DNS zone is the set of DNS records that one party manages for a domain, such as the records that say
    where its website and its mail go. Whoever can edit the zone controls where the domain's traffic goes. Here:
    AzWorkspace compares the customer's zone with what it wrote at every run.

[^dnssec]: DNSSEC (DNS Security Extensions) adds digital signatures to DNS answers, so that a resolver can detect forged
    or altered answers.

[^domain-registrar]: A registrar is a company that is accredited to sell and manage domain names. The registrant is the
    person or organization that is recorded as the holder of a domain name.

[^domain-string]: A domain string is a fixed label that is mixed into the bytes before they are signed or hashed, so
    that a signature made for one kind of message cannot be reused as a valid signature for another kind. This technique
    is called domain separation. Here: each signed structure has its own domain string, for example `azlin-map-v1` for
    the map (2.5, 2.11).

[^dry-run]: A dry run goes through all the steps of an operation and reports what it would do, without changing
    anything.

[^dsa]: The Digital Services Act (DSA) is a European Union regulation on online intermediary services such as
    hosting providers. It requires, among other things, a way to report illegal content and an explanation to users
    whose content is restricted; the duties are larger for larger services. Here: the legal address is the DSA point
    of contact for authorities and users (3.9).

[^dscp]: DSCP (Differentiated Services Code Point) is a field in the IP header with which a sender marks the priority
    class of a packet, so that routers can treat it differently.

[^e-evidence]: The e-Evidence rules are a European Union framework under which an authority of one member state can
    send a production order or a preservation order for electronic evidence directly to a service provider in
    another member state.

[^e-invoice]: An e-invoice is an invoice that is issued as structured, machine-readable data (XML), so that software can
    read and process it automatically, unlike a paper invoice or a plain PDF.

[^ebpf]: BPF (Berkeley Packet Filter), in its current form called eBPF, is a Linux kernel feature that runs small,
    safety-checked programs inside the kernel, for example to filter or steer network packets or to trace what the
    system is doing. The programs are loaded from user space and verified by the kernel before they run.

[^ecn]: ECN (Explicit Congestion Notification) lets a router mark a packet as "congested" instead of dropping it. The
    receiver reports the mark to the sender, which slows down before packets are lost.

[^ed25519]: Ed25519 is a public-key signature scheme on the Curve25519 elliptic curve. The holder of a private key signs
    data, and anyone with the public key can verify the signature; keys and signatures are small and operations are
    fast.

[^efail]: EFAIL is the name of a group of attacks on encrypted email (OpenPGP and S/MIME). They trick a mail program
    into sending the decrypted text of an encrypted message to an attacker, for example through remote content that is
    loaded in an HTML mail which mixes attacker-controlled parts with the encrypted part.

[^efi-system-partition]: The EFI system partition is the small partition on a disk from which a computer with UEFI
    firmware loads its boot loader. Other programs can keep small files on it too. Here: a node can read `node.json`
    from the boot disk's EFI partition (2.2).

[^embedded-replica]: A libSQL embedded replica is a local copy of a remote libSQL database: an application keeps the
    copy in a file next to it and syncs it by pulling changes from the remote primary. Here: the standby machine
    keeps one per control database, pulling Turso's changes (4.2, marked check).

[^embedding]: An embedding is a list of numbers that a machine-learning model computes from a piece of content, such as
    a text or an image, so that similar content gets similar numbers. Search systems compare embeddings to find related
    items without matching exact words. Here: embeddings are derived data computed on devices, sealed with space keys
    and synced like files.

[^eml]: An `.eml` file stores one email message in the standard internet message format: the headers, followed by the
    body and the attachments. Most mail programs can open it, and it is a common way to keep or export single messages.
    Here: the mail space holds messages as `.eml` files (6.3).

[^en-16931]: EN 16931 is the European standard that defines the data model of an electronic invoice: which fields an
    invoice has and what they mean. It can be written in more than one XML syntax.

[^enclave]: An enclave (a trusted execution environment) is an isolated part of a computer in which a program runs with
    its memory protected, even from the operator of the machine. Hardware features such as AMD SEV-SNP, Intel TDX, Intel
    SGX and AWS Nitro Enclaves provide enclaves. A program inside can prove to others which code it runs, so that they
    can decide whether to give it a secret. Here: attested key release gives a folder's key only to an enclave (6.8).

[^enclave-measurement]: An enclave is a hardware-isolated environment in which code runs protected even from the
    machine's owner. Its measurement is a hash of the code and settings loaded into it, which the hardware signs, so
    that a remote party can check what runs there before it hands over a secret.

[^end-to-end-encryption]: In end-to-end encryption, data is encrypted on the sender's device and decrypted only on the
    recipient's device, so the servers in between cannot read it.

[^enospc]: ENOSPC is the Unix error code for "no space left on device"; a write fails with it when the disk is full.

[^entitlement]: An entitlement is a record of what a customer is allowed to use because of a purchase or a plan. A
    service checks the entitlement to decide which features a customer gets. Here: the payments service signs
    entitlements (1.3).

[^entra-id]: Microsoft Entra ID (formerly Azure Active Directory) is Microsoft's cloud identity provider, used by
    companies to sign employees in to Microsoft 365 and other applications.

[^epoch]: An epoch is a version number that is raised whenever the thing it numbers changes in a way that matters, such
    as a new key or a new membership list. Comparing two epochs tells any party which version is newer. Here: an epoch
    is numbered with its subject: map epoch, secret epoch, space key epoch, policy epoch (1.3).

[^epoll]: epoll is the Linux mechanism with which a program waits for many network connections at once: the kernel
    reports which of them are ready to read or write, so the program does not have to check each one. A design built on
    it is called readiness-based.

[^eprint]: The IACR Cryptology ePrint Archive (ePrint) is an online archive where cryptography researchers publish
    papers, often before formal peer review. Papers are cited by year and number.

[^erasure-coding]: Erasure coding splits data into k data shards and computes m extra parity shards, so that the
    original data can be rebuilt from any k of the k + m shards. Storage systems use it instead of plain copies because
    it survives the loss of several disks or servers with less extra space. Here: the store codes a stripe of up to 4
    MiB as `k + m` shards, and a pack is one stripe.

[^executable-bit]: On Unix-like systems every file has permission bits, and the executable bit marks a file as a
    program or script that the system may run directly.

[^exfat]: exFAT is a Microsoft file system for flash media such as SD cards and USB sticks. Unlike FAT32, it has no
    limit of 4 GiB on the size of a file.

[^exif]: EXIF (Exchangeable Image File Format) is metadata that a camera or phone stores inside a photo file, such as
    the date, the camera model and often the place where the photo was taken.

[^ext4]: ext4 is a widely used Linux file system.

[^failover]: Failover is the switch of a service from a failed or unavailable primary to a standby copy, so that the
    service continues. It can happen automatically or as a deliberate act.

[^failure-domain]: A failure domain is a group of components that can fail together because they share something, for
    example one disk, one server, one rack or one datacenter. Placement rules spread the pieces of data over several
    failure domains, so that losing one domain does not lose data.

[^fallocate]: fallocate is a Linux call that reserves disk space for a file in advance without writing data into it. A
    file prepared this way can perform differently from one that was filled with zeros first.

[^fastcdc]: FastCDC is a fast algorithm for content-defined chunking: it finds chunk boundaries from the data itself
    with a rolling hash and keeps every chunk between a minimum and a maximum size. Here: the average chunk is 1 MiB,
    the minimum 256 KiB and the maximum 4 MiB.

[^fat32]: FAT32 is an older Microsoft file system that is still common on USB sticks and SD cards; its Linux driver is
    called vfat. A file on it can be at most 4 GiB minus one byte, and it stores times with a precision of two seconds.

[^fcm]: Firebase Cloud Messaging (FCM) is Google's service for delivering notifications and messages to apps on Android
    devices and other platforms, including when the app is not running. A message can be sent with normal or high
    priority.

[^fdatasync]: fdatasync is like fsync but skips flushing file metadata (such as timestamps) that is not needed to read
    the data back. It is therefore somewhat cheaper.

[^ffmpeg]: FFmpeg is an open-source collection of programs and libraries that decode, encode and convert nearly every
    audio and video format. It is written mostly in C and is widely used inside other software.

[^fido2]: FIDO2 is a standard for signing in or signing data with a hardware security key or a device's built-in
    authenticator; WebAuthn is its web part. The private key never leaves the authenticator.

[^fifo]: A FIFO (first in, first out), also called a named pipe, is a special file through which one program passes data
    to another. Opening it for reading can wait until another program opens it for writing, so a program that opens one
    blindly can block forever.

[^file-descriptor]: A file descriptor is a small number that the operating system gives a program for an open file or
    folder. Later calls can name things relative to that handle instead of by a full path, which avoids races on the
    path.

[^file-provider]: A File Provider extension is an app extension on iOS and macOS that lets an app show its own files,
    which may be stored remotely, inside the system Files app and in other apps' file pickers. The operating system runs
    it as a process separate from the app.

[^file-system-access-api]: The File System Access API is a web browser feature that lets a web page, after the user
    grants permission, read and write real files and folders on the user's computer. It is available in Chromium-based
    browsers and not in all others. Without it, a page can only let the user pick files to upload and offer files to
    download.

[^file-watcher]: Operating systems can tell a program when files in a folder change: FSEvents on macOS, inotify on Linux
    and ReadDirectoryChangesW on Windows. These notices can be lost or can overflow, so a program cannot rely on them
    alone.

[^five-tuple]: A 5-tuple is the five values that identify a network flow: source address, source port, destination
    address, destination port and protocol. Network cards use it to spread flows over their receive queues.

[^fixed-point]: Fixed-point arithmetic calculates with fractions by using integers, where an integer stands for a fixed
    number of fractional units. Integer results are identical on every processor, while floating-point results can
    differ slightly between processors and compilers.

[^flame-graph]: A flame graph is a diagram of a profile that shows where a program spends its time or memory: each box
    is a function, and wider boxes cost more. Engineers use it to see at a glance which functions are worth optimizing.

[^flow-control]: Flow control limits how much data a sender may have in flight, so that a fast sender cannot overwhelm a
    slow receiver. In QUIC the receiver grants credit, an allowed amount of data, for each stream and for the whole
    connection, and the sender must stop when the credit is used up. Here: `azlin/1` relies on QUIC's own flow control
    and adds no second layer (2.5).

[^fluent]: Fluent is a localization system created at Mozilla. Translations are written in a simple text format that can
    express the plurals, genders and other grammar of each language, so that program code needs no language-specific
    rules. Here: every string of every app is translated with Fluent, and each app has a Language setting (6.1).

[^fly-io]: Fly.io is a cloud hosting company that runs applications as small virtual machines in data centers in many
    regions. Teams use it to run a service close to its users without operating their own servers.

[^foreground-service]: On Android, a foreground service is a long-running task that shows a persistent notification, so
    that the user knows it is running. The system limits how long some kinds of foreground service may run.

[^forward-secrecy]: Forward secrecy means that recorded encrypted traffic stays unreadable even if a long-term key is
    stolen later, because every session uses temporary keys that are deleted after use.

[^fstat]: fstat is the system call that returns a file's size, times, link count and other metadata from an open file
    handle. Reading it before and after a file is used shows whether the file changed in between.

[^fsync]: fsync is an operating-system call that does not return until the data written to a file has reached the
    physical disk. It is slow compared with an ordinary write, which may only reach the operating system's memory cache
    first.

[^fuse]: FUSE (Filesystem in Userspace) lets an ordinary program provide a file system on Linux, so that files can be
    fetched or computed on demand when applications open them.

[^fuzzing]: Fuzzing tests a program by feeding it very many random or deliberately malformed inputs to find crashes and
    security bugs. A fuzz target is the small entry point that the fuzzer calls with each input.

[^gatekeeper]: Gatekeeper is the macOS feature that checks apps and files that came from outside, such as downloads,
    before they run for the first time. macOS marks such files with the `com.apple.quarantine` attribute.

[^gdpr]: The General Data Protection Regulation (GDPR) is the European Union's data-protection law. It gives people
    rights over their personal data, such as access and erasure, and puts duties on the organizations that handle that
    data.

[^gdpr-article-9]: Article 9 of the GDPR sets stricter rules for special categories of personal data, which include
    biometric data used to identify a person, and allows processing them only in listed cases, such as explicit consent.
    Here: faces are off by default for teams and business because they are biometric data (6.7).

[^genesis-entry]: In a log whose entries are chained by hashes, the genesis entry is the first one, which has no
    predecessor. Later entries are linked to it through the chain, so its hash identifies the log and never changes.

[^git-hooks]: Git hooks are scripts in a repository's `.git/hooks` folder that Git runs automatically at certain
    events, for example before a commit. Git runs a hook only if its file has the executable bit.

[^golden-fixtures]: A golden fixture, also called a golden file, is a stored, known-correct example of an output, such
    as an encoded message. Automated tests compare newly produced output with it byte for byte, so any unintended change
    to a format is caught. Here: `azlin-contract` provides golden fixtures for the signed structures (2.5).

[^goodput]: Goodput is the rate at which useful data actually arrives at the receiver, without retransmitted packets and
    protocol overhead.

[^google-takeout]: Google Takeout is a Google tool with which a user downloads a copy of their data from Google services
    as archive files.

[^gotatun]: GotaTun is a WireGuard implementation that Mullvad announced (see section 13). Here: AzCtl uses GotaTun
    (S10).

[^gro]: Generic receive offload (GRO) is the receiving counterpart of generic segmentation offload: the kernel or the
    network card merges several incoming packets into one larger buffer before it hands them to the program. This
    lowers the CPU cost per packet.

[^group-commit]: Group commit makes several writes durable together with one flush to disk, instead of one flush for
    each write. The cost of the flush is shared, which raises throughput.

[^gso]: Generic segmentation offload (GSO) lets a program hand the operating system one large buffer that is split into
    many network packets later, by the kernel or the network card, which lowers the CPU cost per packet. With UDP it
    allows many datagrams to be sent with a single system call.

[^gstreamer]: GStreamer is an open-source multimedia framework, common on Linux, that builds playback and conversion
    pipelines from plug-in components such as decoders. Linux distributions ship it as shared libraries that
    applications can use.

[^hard-link]: A hard link is a second name for the same file data on the same file system. Both names refer to one
    inode, so a change made through one name shows through the other.

[^harvest-now-decrypt-later]: "Harvest now, decrypt later" describes an attacker who records encrypted traffic today in
    order to decrypt it years later, when a quantum computer can break the key exchange that protected it.

[^hash-chain]: In a hash chain every entry contains the hash (a cryptographic fingerprint) of the entry before it.
    Changing, removing or reordering an old entry changes the hashes of all later entries, so tampering is detected.

[^hashicorp-vault]: HashiCorp Vault is a server for storing secrets and keys and for controlling and logging who may use
    them.

[^haystack]: Haystack is the photo-storage design that Facebook described, in which many small objects, called needles,
    are appended to large volume files and an index records where each one is. This avoids a file-system lookup for
    every object. Here: the append-only volume files and needles of this section follow that design.

[^hba]: A host bus adapter (HBA) connects a computer to storage devices. In IT ("initiator target") mode it passes every
    disk straight through to the operating system, while in RAID mode it hides the disks behind a virtual volume.

[^headless]: A headless program runs in the background without a graphical user interface; it is controlled by
    configuration or by other programs. Such programs are useful on servers and in automation, where nobody sits in
    front of them.

[^heartbeat]: A heartbeat is a small signal that a process sends at regular intervals to show that it is still alive.
    When the signals stop, others assume that it has failed.

[^hedged-read]: A hedged read sends a second request for the same data to another holder of a copy or shard when the
    first answer is slow, and uses whichever answer arrives first. It trades a little extra load for a lower
    worst-case delay.

[^hkdf]: HKDF (HMAC-based Key Derivation Function) turns a shared secret into one or more new keys, each tied to a
    stated purpose, so that one secret can safely produce several independent keys.

[^hls]: HTTP Live Streaming (HLS) is a video streaming format in which a video is cut into short segments that are
    listed in a playlist, usually at several quality levels called renditions, so a player can switch quality while
    playing. Here: a file version's pointer can list `streams` in this style.

[^hmac]: HMAC is a way to compute a keyed hash: a fingerprint of some data that can be produced and checked only with a
    secret key. Without the key, an attacker cannot test guesses against it. That matters for inputs with few possible
    values, such as network addresses, where a plain hash could be reversed by trying every value.

[^hnsw]: HNSW (Hierarchical Navigable Small World) is an index structure for finding the stored vectors nearest to a
    query vector quickly, without comparing the query with every vector. For small collections a flat search, which
    compares the query with every vector, is simple and fast enough. Here: each device uses flat int8 vectors up to
    ~100k items and HNSW above that (6.7).

[^hole-punching]: Hole punching is a technique that lets two devices behind home or carrier routers connect directly.
    Both send packets to each other's public address at about the same time, so that each router creates a mapping
    that lets the other's packets in. It works with some kinds of NAT and fails with others.

[^homomorphic-encryption]: Homomorphic encryption allows calculations on encrypted data without decrypting it, so that a
    server can answer a query without learning the query or the data. It is much slower than ordinary computation. Here:
    private nearest-neighbour lookups under it are only a later option, and server-assisted machine learning is not
    planned (6.7).

[^hosted-checkout]: A hosted checkout is a payment page that the payment provider runs itself. The shop sends the
    customer there to pay, and the provider reports the result back to the shop. Here: the shop screen in the apps
    opens the provider's hosted checkout in a webview (2.4).

[^hot-path]: The hot path is the part of the code that runs for nearly every request, so its cost is multiplied by the
    request rate and small inefficiencies add up. Designers therefore keep it as simple and cheap as possible.

[^hotlinking]: Hotlinking means linking to a file that is hosted on someone else's server directly from one's own web
    page or app, so that the other server's bandwidth pays for every visitor.

[^hpack]: HPACK is the header-compression format of HTTP/2. It saves bytes by replacing header fields that were sent
    before with short references into a table that sender and receiver both keep. Here: `azlin/1` carries no HTTP and
    therefore no HPACK (2.5).

[^hrana]: Hrana is the network protocol with which a client talks to a libSQL database server, over HTTP or WebSocket.

[^hsm]: A hardware security module (HSM) is a tamper-resistant device that stores keys and performs cryptographic
    operations with them, so that the keys never leave the device in the clear.

[^http2]: HTTP/2 is the second major version of the HTTP protocol. It carries many requests and responses as
    parallel streams over one TCP connection.

[^hybrid-key-exchange]: A hybrid key exchange runs a classical key exchange and a post-quantum one together and derives
    the shared secret from both, so the secret stays safe unless both are broken. X25519MLKEM768 is the name of such a
    combination of X25519 and ML-KEM-768 in TLS 1.3. Here: the HTTPS clients of the apps offer it second, after
    SecP384r1MLKEM1024. Other connections are listed in 5.5.

[^hydration]: Hydration is the step in which a sync program downloads the real content of a placeholder file, for
    example when an application opens it. Until then the file shows in the folder but takes little or no disk space.

[^icalendar]: iCalendar (RFC 5545) is the standard text format for calendar events and tasks. iTIP (RFC 5546) defines
    how calendar messages such as invitations and replies are exchanged, and iMIP (RFC 6047) defines how those
    messages are carried in email.

[^icmp]: ICMP (Internet Control Message Protocol) carries error and control messages of IP networks, such as
    "destination unreachable". An "echo" message is what the ping tool sends.

[^ics]: An .ics file uses the iCalendar format: a standard text format for calendar events that calendar programs can
    import and export.

[^idempotent]: An operation is idempotent when running it again gives the same result as running it once, so repeating
    it after a failure is safe.

[^idp]: An identity provider (IdP) is the service where a company keeps its users' accounts and where they sign in.
    Other applications rely on the IdP's answer instead of checking passwords themselves.

[^iframe-sandbox]: An iframe embeds one web page inside another. Its `sandbox` attribute restricts what the embedded
    page may do: `allow-scripts` lets it run scripts, and without `allow-same-origin` it is treated as coming from a
    separate, empty origin, so it cannot read the embedding page's storage or cookies. Here: ShareDot pages run in an
    iframe with `sandbox="allow-scripts"` and never `allow-same-origin`.

[^imap]: IMAP (Internet Message Access Protocol) is the standard protocol that mail programs use to read and manage mail
    that stays stored on a server. Because the mail stays on the server, several devices can see the same mailbox.

[^immutable-caching]: A response marked `immutable` in the HTTP `Cache-Control` header tells the browser that the file
    will never change at that address, so the browser keeps it and does not check again with the server. Sites
    typically use it for files whose names change whenever their content changes.

[^impressum]: An Impressum is the legal notice that the operator of a website in Germany and some neighbouring countries
    must publish, with the operator's name, postal address and contact details.

[^in-app-purchase]: In-app purchase is the way an app on a phone sells digital goods through the phone platform's own
    payment system. StoreKit is Apple's framework for it and Play Billing is Google's; the store takes the payment and
    returns a record of the purchase that a server can verify. Here: the payments service verifies the store's signed
    transaction and signs the entitlement (2.4).

[^inclusion-proof]: An inclusion proof is a short cryptographic proof that a given entry is part of a log. A client can
    check it without downloading the whole log.

[^indexeddb]: IndexedDB is a database built into web browsers. A web page can store structured and binary data in it
    on the user's device; the data belongs to one website (origin) and stays after the page is closed.

[^inline-pgp]: Inline PGP is the older way of using OpenPGP in email: the encrypted or signed text is placed directly in
    the message body. PGP/MIME is the newer way, which keeps the encrypted parts and the attachments in separate message
    parts. Here: inline PGP from old clients is read, never written (6.3).

[^inode]: An inode is the file system's record of one file: its size, owner, times and the location of its data. Every
    file on a Unix-like file system has an inode number that is unique within that file system.

[^installer-packages]: PKG is the installer package format of macOS. MSI and MSIX are installer package formats of
    Windows. Device-management systems can push such packages to the computers they manage.

[^installsnapshot]: InstallSnapshot is the Raft message with which a leader sends a complete snapshot of its state to a
    member that is too far behind to catch up from the log. Here: a damaged voter may receive the leader's snapshot this
    way.

[^instance-metadata-service]: A cloud or hosting provider often runs a metadata service that a rented server can ask
    for facts about itself and for the configuration data that its owner supplied for the first boot. The server
    reaches it at a link-local address, an address that is valid only on the local network segment. Here: a node looks
    for `node.json` there, with one URL shape per provider, and the address in those URLs is 169.254.169.254 (2.2).

[^int8]: int8 means that each number is stored as an 8-bit integer instead of a 32-bit floating-point number. This makes
    a vector about four times smaller, at a small loss of precision. Here: the image embeddings are 512-768 dimensions,
    int8 (6.7).

[^io-scheduler]: An I/O scheduler is the part of the operating system's block layer that decides in which order read and
    write requests go to a disk. `mq-deadline` sorts requests by position on the disk and gives each a deadline so that
    none waits too long. BFQ (Budget Fair Queueing) is another Linux scheduler; it shares disk time fairly between
    programs.

[^io-uring]: io_uring is a Linux interface for asynchronous input and output: a program puts many requests into a
    shared queue and the kernel completes them without one system call per request. It can lower the CPU cost of busy
    servers, and it has been the source of several kernel security vulnerabilities.

[^ipmi]: IPMI is a standard interface to a server's baseboard management controller (BMC), a small separate computer on
    the board. It lets an administrator switch the server on and off, see its console and attach a virtual disk or an
    ISO image over the network, even when no operating system is running. Vendors build their own versions of it, such
    as Dell's iDRAC.

[^iptables]: iptables is the older Linux firewall tool; it sets rules in the kernel's netfilter packet-filtering
    framework. INPUT and PREROUTING are chains of rules at different points of the packet path, and the "raw" table is
    evaluated before connection tracking. nftables is its successor.

[^ipv6-nd]: IPv6 neighbour discovery (ND) is how IPv6 hosts find the link-layer addresses of other hosts and the routers
    on a local network; it takes the place of ARP in IPv4. Link-local addresses are valid only on the directly connected
    network segment.

[^ipv6-privacy-extensions]: IPv6 privacy extensions make a device use temporary, randomly generated addresses for
    outgoing connections instead of an address derived from its network card's hardware address. The temporary address
    changes from time to time, so connections are harder to tie to one device.

[^ipxe]: PXE (Preboot Execution Environment) lets a computer start by loading its boot software over the network
    instead of from a local disk. iPXE is a widely used open-source network-boot program that can run scripts, for
    example to choose what to load. Here: the kernel command line can be set in an iPXE script, or by Azlin's own PXE
    server in a colocation rack (2.2).

[^iroh]: iroh is a peer-to-peer networking library in which a device is addressed by its public key (its id) and
    connections go directly between devices when possible. Systems use it for features such as device-to-device sync and
    calls.

[^iso-image]: An ISO image is a single file that holds the complete contents of a disc. Written to a USB stick or
    attached to a virtual machine, it lets a computer start (boot) from it.

[^jittered-backoff]: Backoff means waiting longer after each failed attempt before trying again, so that a struggling
    server is not flooded. Jitter adds a random amount to each wait, so that many clients that failed at the same moment
    do not all retry at the same moment.

[^journal]: A journal is a record that a program writes before it carries out a change that has several steps. After a
    crash, the program reads the journal to see which steps were done and then finishes or undoes the change.

[^json-web-token]: A JSON Web Token (JWT) is a compact token whose content is a set of claims written in JSON and
    protected by a signature. A server that knows the signing key can check the token without looking anything up.

[^jumpcloud]: JumpCloud is a commercial cloud service that combines a user directory, single sign-on and device
    management for companies.

[^jwt]: An ID token is a signed statement, usually in the JSON Web Token (JWT) format, in which an identity provider
    tells a program who a user is. A program that receives one must check the signature, the issuer, the audience, the
    expiry and the nonce, must pick the key by its key id (`kid`), and must refuse a token whose algorithm field is
    `alg: none` (unsigned). Mistakes in these checks are a common source of security bugs.

[^kernel-command-line]: The kernel command line is a string of parameters that the boot loader hands to the Linux kernel
    when it starts.

[^kexec]: kexec starts a new Linux kernel directly from the running one, without going through the firmware and a full
    reboot. `kexec_file_load` is the system call that loads the new kernel from a file. Here: a node starts a new image
    this way, after its checks (2.20).

[^key-ceremony]: A key ceremony is a prepared, often witnessed procedure for creating, backing up or replacing an
    important key, so that no single person controls it and every step can be checked afterwards.

[^key-escrow]: Key escrow means that a trusted party holds a copy of a cryptographic key, or a way to rebuild it, so
    that data can still be opened if the owner loses the key. Whoever holds the escrow key can open the data too, so it
    needs strong protection. Here: the company holds a recovery key that can open managed members' keys (1.3).

[^key-fingerprint]: A key fingerprint is a short value computed from a public key, usually shown as hexadecimal digits.
    Two people compare it to check that they hold the same key and that nobody has swapped it.

[^key-rotation]: Rotating a secret such as a token or a key means replacing it with a new one, on a schedule or after a
    suspected leak, and then retiring the old one. Rotation limits the damage of a leaked secret.

[^key-wrap]: To wrap a key means to encrypt it with another key, or to a recipient's public key, so that only the holder
    of that other key can recover it. Systems wrap keys so that a few master keys protect many others and so that a key
    can be passed to a new holder without being exposed.

[^keychain]: A keychain is the secure credential store of an operating system such as iOS or macOS, where apps keep keys
    and secrets protected by the system. An item has an accessibility class that says when it can be read, for example
    only while the device is unlocked or after the first unlock since start.

[^keycloak]: Keycloak is an open-source identity and access management server. Companies run it to sign users in to
    their applications, and it can connect to other user directories.

[^keyring]: An operating system keyring (for example the macOS Keychain, Windows Credential Manager or the Linux Secret
    Service) is a protected store in which programs keep keys and passwords that the system guards.

[^kill-9]: `kill -9` ends a program at once with a signal that the program cannot catch, so it gets no chance to clean
    up. It is the usual way to simulate a crash.

[^kit]: KIT is the Karlsruhe Institute of Technology, a German research university.

[^kms]: A key management service (KMS) is a service that creates, stores and uses encryption keys on behalf of other
    programs, with access control and an audit log, so that the programs do not hold the keys themselves.

[^kosit-validator]: The KoSIT validator is a validation program from KoSIT, the German coordination office for IT
    standards in public administration. It checks e-invoices against the XRechnung rules.

[^ktls]: kTLS (kernel TLS) is a Linux feature that lets the kernel do the encryption and decryption of a TLS
    connection after the handshake, which can save copying data between the kernel and the application.

[^kvm]: KVM (Kernel-based Virtual Machine) is the virtualization built into the Linux kernel. With it, a program such
    as QEMU can run virtual machines at close to the speed of real hardware.

[^kvm-console]: A KVM console, from "keyboard, video, mouse", is a remote console that shows a server's screen and
    sends keyboard and mouse input to it over the network, even before an operating system runs. Hosting providers
    offer it for rented servers. It is not the Linux KVM hypervisor.

[^language-binding]: A language binding is a thin layer that lets code written in one programming language use a library
    written in another. A library can then be written once and offered to programs in several languages.

[^last-writer-wins]: Last-writer-wins is a rule for conflicts in which the version with the latest timestamp replaces
    the other. It is simple, but it silently discards one side's change and depends on clocks being correct.

[^ldap]: LDAP (Lightweight Directory Access Protocol) is a standard protocol for reading and searching a directory of
    people, groups and computers, such as a company's user list.

[^learner]: In Raft, a learner is a member that receives the replicated log but does not vote and does not count toward
    the majority. It is a way to bring a new or repaired member up to date before it becomes a voter.

[^lease]: A lease is a lock that expires after a set time unless it is renewed, so that a crashed holder cannot block
    others forever. Systems use leases to make sure only one process at a time does a job, such as cleaning up storage.

[^least-squares]: A least-squares fit is the straight line through a set of points that has the smallest sum of
    squared distances to them. Its slope is the trend: how much the value grows or shrinks per step, here per day.
    Here: a trend is fitted over the last 7 days and over the last 28 days (4.3).

[^ledbat]: LEDBAT (Low Extra Delay Background Transport) is a delay-based congestion-control algorithm for background
    transfers. It uses spare capacity and backs off early, as soon as queues start to grow, so that it does not delay
    other traffic. LEDBAT++ is a later refinement of it. A scavenger transport is one that deliberately yields to other
    traffic.

[^legal-hold]: A legal hold is a rule that prevents deleting or changing certain data while it may be needed for legal
    proceedings or an investigation, even if retention rules would allow deletion. Here: a legal hold on a space or an
    object is set by admins, or by the operator from an authority request.

[^leitweg-id]: The Leitweg-ID is the identifier that routes an invoice to a public-sector recipient in Germany. An
    e-invoice to a public body carries it.

[^lepton]: Lepton is a lossless compression format for JPEG images: it makes the file smaller and can restore the
    exact original JPEG bytes. Storage services use it to save space on photos.

[^libsql]: libsql is a fork of SQLite, the embedded SQL database, that can also run as a server and be reached over a
    network, for example over HTTPS. A system uses it when several machines must share one SQLite-compatible database.

[^linearizability]: A history of operations on shared data is linearizable if the results look as if every operation
    took effect at one instant between its start and its end, in an order that agrees with real time. Checking
    recorded histories for it finds lost or reordered updates.

[^lmtp]: LMTP (Local Mail Transfer Protocol, RFC 2033) is a protocol, similar to SMTP, for handing a received message
    to a local mailbox store instead of relaying it onward.

[^load-balancer]: A load balancer spreads incoming requests over several servers, so that no single server is
    overloaded and a failed server can be skipped.

[^loopback-address]: 127.0.0.1 is the loopback address: it always means "this computer". A service that listens only on
    it can be reached only by programs running on the same machine, not over the network.

[^lrc]: A locally repairable code (LRC) is an erasure code that adds a few local parity pieces over small groups of
    pieces, so that one lost piece can be rebuilt by reading only its group instead of reading many pieces from all
    over the cluster. It uses somewhat more storage than a plain Reed-Solomon code, in exchange for less repair
    traffic.

[^lru]: An LRU (least recently used) map keeps a bounded number of entries and, when it is full, discards the entry that
    has gone unused the longest. It bounds the memory used by tables of counters or connection state.

[^lto]: Linear Tape-Open (LTO) is the common standard for magnetic tape cartridges and drives. A cartridge is written and
    read from one end to the other, so reaching a position takes up to minutes; a drive must load (mount) a cartridge
    before it reads. LTO-9 holds 18 TB per cartridge. Here: the medium of the planned `archive` class (2.22).

[^mac]: A message authentication code (MAC) is a short value computed from a message and a secret key. Only holders of
    the key can compute or check it, so it shows that the message came from a key holder and was not changed.

[^mail-ingress]: Mail ingress is the point where incoming email enters a system: the server that accepts mail from other
    mail servers. A sending relay is a server that takes outgoing mail and delivers it onward to the recipient's mail
    server.

[^mark-of-the-web]: Mark of the Web is a tag that Windows attaches to files that came from the internet or another
    untrusted source. Windows then shows warnings or runs extra checks before such a file is opened or run.

[^masque]: MASQUE is a set of techniques for tunnelling UDP and other traffic through an HTTP proxy. The proxy forwards
    the traffic, so the destination sees the proxy's address instead of the client's. Here: AzDrive can tunnel its QUIC
    connection through a configurable MASQUE proxy (5.15).

[^max-min-fairness]: Max-min fairness is a rule for sharing a limited resource among several users: a user that
    needs less than an equal share gets what it needs, and the capacity that is left is divided equally among the
    users that need more. Here: every shared resource is divided this way (3.8).

[^max-path]: MAX_PATH is the traditional Windows limit on the length of a file path: 260 characters. Many programs and
    older interfaces still fail on longer paths.

[^mbox]: mbox is a file format that stores many email messages, one after another, in one plain file.

[^mdm]: Mobile device management (MDM) is software and a protocol with which a company enrolls, configures and checks
    its phones and computers, for example to push settings and apps or to issue device certificates.

[^mdns]: Multicast DNS (mDNS) lets devices on a local network find each other by name without a DNS server: a device
    asks the whole network, and the device that owns the name answers.

[^measurement]: In confidential computing, a measurement is a cryptographic hash of the code and the configuration that
    was loaded into an enclave. It is part of the attestation evidence, and a verifier compares it with the value it
    expects. Here: an admin's `app_grant` can release a key to a given measurement (6.8).

[^media-foundation]: Media Foundation is Microsoft's framework for playing, encoding and decoding audio and video on
    Windows.

[^media-source-extensions]: Media Source Extensions (MSE) is a web browser feature that lets a web page hand audio and
    video data to the browser's built-in player piece by piece, instead of giving it the address of one finished file.
    The page can therefore fetch, decrypt or choose the pieces itself. Here: the browser app uses it to play video and
    audio while it downloads (5.12).

[^mediacodec]: MediaCodec is the Android interface that gives apps access to the device's audio and video encoders and
    decoders.

[^merkle-tree]: A Merkle tree is a tree of hashes: each leaf is the hash of one entry, and each inner node is the hash
    of its children. The top hash (the root) summarizes all entries; a short path of hashes proves that an entry is in
    the tree, and any change to an entry changes the root. A signed root at a point in time is called a checkpoint, and
    witnesses cosign checkpoints to show that they saw the same log. Here: Azlin's public release log is a Merkle tree
    whose checkpoints independent witnesses cosign (2.20).

[^mib]: A mebibyte (MiB) is 1,048,576 bytes (2 to the power of 20), the binary counterpart of the megabyte, which is
    1,000,000 bytes. Storage software often uses binary units because block and page sizes are powers of two.

[^mime]: MIME (Multipurpose Internet Mail Extensions) is the format that lets an email message carry several parts,
    such as plain text, HTML and attachments, in different encodings and character sets.

[^ml-dsa]: ML-DSA (Module-Lattice-based Digital Signature Algorithm, standardized by NIST as FIPS 204) is a digital
    signature scheme designed to stay secure against attackers with quantum computers. It can be used next to a
    classical signature such as Ed25519. Here: a team log entry has an Ed25519 `sig` field and an ML-DSA `pq_sig` field.

[^ml-kem]: ML-KEM (Module-Lattice-based Key-Encapsulation Mechanism, standardized by NIST as FIPS 203) is a key-exchange
    primitive designed to stay secure against attackers with quantum computers: one side encapsulates a fresh shared
    secret to the other side's public key.

[^ml-runtimes]: ONNX Runtime, Core ML and candle are programs that run trained machine-learning models on a device: ONNX
    Runtime runs models in the ONNX format on many platforms, Core ML is Apple's framework for its own devices, and
    candle is a machine-learning framework written in Rust. Here: the runtime is a build-time choice (6.7).

[^mlock]: `mlock` is a system call that pins a range of memory in RAM, so that the operating system never writes it to
    swap on disk. Programs use it for secrets. Here: a node keeps its opened secrets in locked memory (2.19).

[^mls]: Messaging Layer Security (MLS) is an Internet standard for end-to-end encrypted group messaging. It arranges the
    members' keys in a tree, so adding or removing a member costs a number of operations that grows only slowly with the
    group size. Here: a tree in this style can later be added behind the same envelope.

[^modalias]: A modalias is a string with which the Linux kernel describes a hardware device (for example its bus, vendor
    and device identifiers); the kernel uses it to find the driver that matches the device.

[^monotonic-clock]: A steady (monotonic) clock only moves forward at a constant rate and ignores changes of the
    wall-clock time, such as a time correction or a manual change. Programs use it to measure how much time has passed,
    not to tell what time it is.

[^msg-zerocopy]: MSG_ZEROCOPY is a Linux socket option that lets a program send data without the kernel first copying it
    into its own buffers. The kernel sends straight from the program's memory and reports later, in a completion
    notice, that the buffer may be reused. The bookkeeping has a cost, so it pays off only for large sends.

[^mss-clamping]: MSS clamping rewrites the maximum segment size that two TCP endpoints announce to each other when they
    set up a connection, so that their packets are small enough for the path and need no fragmentation.

[^mta]: A mail transfer agent (MTA) is the server program that receives email from other servers, queues it and passes
    it on, using SMTP. Here: Stalwart is the MTA of the default path, and `azlin-deliver` has a fallback for other MTAs
    (6.3).

[^mta-sts]: MTA-STS (Mail Transfer Agent Strict Transport Security) lets a domain publish a policy that says other mail
    servers must deliver its mail only over encrypted TLS connections to its listed mail servers.

[^mtime]: mtime is the modification time of a file: the last time its content was written. Programs can set it freely,
    so it is not a reliable proof that a file did or did not change.

[^mtu]: The MTU (maximum transmission unit) is the largest packet, in bytes, that a network link can carry without
    splitting it. A tunnel such as WireGuard adds a header to every packet, so its MTU is smaller than that of the link
    below it.

[^multipath-quic]: Multipath QUIC is an extension of QUIC that lets one connection use several network paths at the same
    time, for example Wi-Fi and a mobile network, and keep working when one path disappears.

[^mustang]: Mustang is an open-source Java project for creating, reading and validating ZUGFeRD and Factur-X invoices.

[^mutable-notification]: On Apple systems a push notification can be marked mutable: a small extension of the app on the
    phone may then change the notification's content before it is shown. Here: the notification extension fetches the
    item, decrypts it on the device and shows the real text instead of the generic one (5.13).

[^mutant]: In testing, a mutant is a copy of a program with a deliberate bug. A test suite catches the mutant when at
    least one test fails on it, which shows that the tests can detect that kind of bug. Here: the harness runs each
    scenario against unsafe mutants of the engine, which must all fail.

[^mx-record]: An MX (mail exchanger) record is a DNS record that names the mail servers that accept the incoming email
    of a domain.

[^n0]: n0 is the company that develops iroh and runs public iroh relay servers. Here: no relay is run by Azlin or n0
    (6.4).

[^nameserver]: A nameserver is a server that answers DNS questions for a domain. The domain's registrar records which
    nameservers are responsible for it, so changing them moves the domain's DNS to another provider.

[^napi]: NAPI is the Linux mechanism with which a network driver switches between interrupts and polling: at high packet
    rates the kernel polls the network card in batches instead of taking one interrupt per packet. Busy polling goes one
    step further and lets the program poll the card itself, which lowers latency at the price of CPU time.

[^nat]: Network address translation (NAT) is what home routers and mobile carriers do when many devices share one
    public address: the router rewrites addresses and ports and lets in only packets that answer outgoing traffic.
    This is why a device behind NAT usually cannot be reached directly from outside. Carrier-grade NAT does the same
    at the scale of a whole provider network.

[^needle]: In Haystack-style storage, a needle is one record in a large volume file: a small header followed by the
    stored bytes. Here: a needle holds one shard, with the 128-byte header described under Needle v2.

[^neighbour-discovery]: Neighbour discovery is the IPv6 protocol with which a computer finds the hardware address of
    another computer on the same network link and learns which routers are there. It plays the role that ARP plays in
    IPv4.

[^netfilter-hook]: Netfilter hooks are fixed points in the packet path of the Linux kernel at which firewall rules can
    inspect packets: for example "ingress" (when a packet arrives on a network device) and LOCAL_IN (for packets
    addressed to the machine itself, after routing).

[^netlink]: Netlink is the Linux kernel interface through which programs configure and query networking, such as
    interfaces, addresses, routes and firewall rules. Generic netlink is its extensible variant, used for example by
    WireGuard.

[^netns]: A network namespace is a Linux feature that gives a group of processes their own private set of network
    interfaces, addresses and routes, as if they ran on a separate machine. Tests use it to build several virtual
    networks on one computer.

[^network-partition]: A network partition is a failure that splits a network into parts that cannot reach each other,
    although the machines in each part keep running.

[^networkquality]: networkQuality is a command-line tool that comes with macOS. It measures the upload and download
    throughput of a connection and its responsiveness, meaning how long requests take while the line is busy.

[^nftables]: nftables is the Linux kernel's packet-filtering framework, the successor of iptables. Administrators
    write rules in it to accept or drop network traffic.

[^nic]: A NIC (network interface card) is the hardware that connects a server to a network. The names 25G and 100G
    stand for link speeds of 25 and 100 gigabits per second.

[^noisy-neighbour]: A noisy neighbour is a tenant of a shared system whose heavy use of a shared resource, such as a
    disk or a network link, slows down the other tenants. A noisy-neighbour test checks that the system keeps serving
    the others fairly.

[^non-extractable-key]: A non-extractable key is a key that a web browser (or a hardware module) uses on behalf of a
    page but will not hand back as bytes. Script in the page can ask it to sign or decrypt but cannot read or copy the
    key, which limits what injected code can take. Here: the browser's keys are stored non-extractable in IndexedDB
    where the browser allows it.

[^nonce]: A nonce ("number used once") is a value that is meant to be used only once. Ciphers such as XChaCha20-Poly1305
    take one with every encryption, and it must not repeat for the same key: reusing a nonce with the same key can
    reveal the plaintext or break authentication. A synthetic nonce is not random but computed from the key and the data
    being encrypted, so equal inputs give equal nonces and different inputs give different ones.

[^noq]: noq is a software library that implements the QUIC protocol. Applications use a QUIC library instead of writing
    the protocol themselves. Here: noq is the QUIC library of the `azlin/1` stack (3.6).

[^notrack]: A "notrack" rule tells the Linux kernel not to create a connection-tracking entry for the matching packets,
    which saves memory and CPU for traffic that does not need tracking.

[^ntfs]: NTFS is the file system that Windows normally uses on its disks.

[^ntp]: The Network Time Protocol (NTP) sets a computer's clock from time servers over the network.

[^nts]: NTS (Network Time Security) adds authentication to NTP, so that a client can be sure that its time answers come
    from the server it asked and were not changed on the way. Its key exchange runs over TCP with TLS. Here: that key
    exchange would need TCP, which nodes do not open (2.4).

[^ntuple]: ntuple filters are rules inside a network card that match packets by fields of their headers (the n-tuple)
    and send them to a chosen receive queue or drop them, without involving the CPU.

[^null-route]: Null-routing (also called blackholing) means that a network discards all traffic to a target address,
    usually to protect the rest of the network during an attack. The target stays unreachable until the route is
    removed.

[^numa]: NUMA (non-uniform memory access) describes servers with several processor sockets, where each socket has memory
    and devices attached directly to it and access to another socket's memory or devices is slower. Pinning work to the
    socket that owns the network card and the disk controller avoids that cross-socket traffic.

[^nvme]: NVMe is a protocol for fast solid-state drives that attach directly to the computer's PCI Express bus.

[^o-direct]: O_DIRECT is a flag for opening a file on Linux that makes reads and writes bypass the operating system's
    page cache, its in-memory copy of file data, and go straight to the disk. Programs use it to avoid keeping the data
    in memory twice; it requires buffers and sizes that are aligned to the disk's block size. Here: shard reads use it
    (2.7).

[^o-nofollow]: `O_NOFOLLOW` is a flag for opening a file: the open fails if the last part of the path is a symbolic
    link, instead of following it to its target.

[^oauth]: OAuth is a standard with which a user lets an application access their account at another service in a limited
    way, without giving the application their password.

[^ocr]: OCR (optical character recognition) turns the text in an image, such as a screenshot or a scanned page, into
    text that a computer can search.

[^ohttp]: OHTTP (Oblivious HTTP, RFC 9458) sends HTTP requests to a server through a relay in an encrypted form, so
    that the relay does not see the content and the server does not see who sent the request.

[^oidc]: OpenID Connect (OIDC) is a standard that lets an application sign a user in through an identity provider, such
    as a company's login service, and learn who the user is. It is built on OAuth 2.0.

[^opaque]: OPAQUE is a password-authenticated key exchange protocol: a user proves knowledge of a password to a server
    and both sides derive a shared secret, but the server never receives the password. It is designed so that stealing
    the server's stored data does not allow pre-computed password guessing. Here: each account has its own OPAQUE server
    setup (`opaque_setup`).

[^openat]: `openat`, `mkdirat`, `renameat` and `unlinkat` are system calls that name a file relative to an already
    opened folder instead of by a full path. They avoid races in which part of a path is replaced, for example by a
    link, between two steps.

[^openldap]: OpenLDAP is an open-source directory server that speaks the LDAP protocol.

[^openpgp]: OpenPGP is a standard for encrypting and signing messages, most often email, with public keys. A sender
    encrypts a message to the recipient's public key, and only the holder of the matching private key can read it. Many
    mail programs support it.

[^openpgpkey]: An OPENPGPKEY record is a DNS record type that holds the OpenPGP public key for one email address, so
    that a mail program can look the key up in DNS. It can be trusted only when the DNS zone is signed with DNSSEC.
    Here: AzWorkspace publishes keys in `OPENPGPKEY` records where the zone has DNSSEC (6.3).

[^openraft]: openraft is a software library that implements the Raft consensus algorithm in the Rust language. Here: the
    metadata group's Raft log is written to two devices before openraft is told that an entry is saved.

[^opfs]: The origin private file system (OPFS) is a storage area that a web browser gives each website (origin) for
    its own files. Other sites cannot read it, and it does not appear in the user's ordinary file manager. It supports
    fast file access from a Web Worker, so a page can keep more data in the browser than a simple key-value store
    comfortably holds.

[^oprf]: An OPRF (oblivious pseudo-random function) is a protocol in which a server that holds a secret key helps a
    client compute a keyed function of the client's input. The client learns only the result, and the server learns
    neither the input nor the result. Password protocols such as OPAQUE use an OPRF to turn a password into a key
    without the server ever seeing the password. Here: the account's OPAQUE server setup consists of an OPRF seed and a
    key pair.

[^out-of-band]: Out of band means over a different channel from the one that carries the request, for example
    confirming a code by phone call instead of in the same chat. It stops an attacker who controls only one channel
    from completing the check.

[^overlay-network]: An overlay network is a virtual network built on top of another network: its packets travel inside
    tunnels over the underlying network and use their own addresses.

[^p-256]: P-256 (also written secp256r1 or prime256v1) is a standard NIST elliptic curve used for signatures and key
    agreement. It is widely supported by the hardware key stores of phones and computers. Here: a device's software keys
    are wrapped by a hardware P-256 binding key.

[^padding]: Padding adds filler bytes to data so that its length does not reveal how large the real content is. Systems
    pad to fixed steps or buckets, so that many different sizes look the same to someone who can see only the length.

[^page-cache]: The page cache is the part of memory in which the operating system keeps recently used file contents, so
    that repeated reads do not have to go to the disk.

[^pam]: PAM (Pluggable Authentication Modules) is the Linux framework through which programs check who a user is. The
    administrator chooses which modules are used, for example a password or a fingerprint reader.

[^passkey]: A passkey is a sign-in credential based on a public-private key pair that the user's device or password
    manager keeps, unlocked by a fingerprint, a face or the device PIN; it replaces a password and is based on the
    WebAuthn standard. Some passkeys can also produce a secret value through the PRF extension (pseudo-random function),
    which an application can use as an encryption key.

[^pci]: PCI (Peripheral Component Interconnect, today mostly PCI Express) is the bus that connects components such as
    network cards and storage controllers to a computer. Each component on it is a "function" with its own vendor and
    device identifiers.

[^pdf-a-3b]: PDF/A-3b is an ISO standard for long-term archival PDF files. Its part 3 allows other files, such as XML
    data, to be embedded in the PDF, and conformance level b makes sure that the pages look the same when they are shown
    later.

[^pdf-associated-files]: In a PDF, `/AF` is the list of associated files, that is, files embedded in the document, and
    `/AFRelationship` states how each of them relates to the document, for example as data or as an alternative
    representation.

[^perc]: PERC is the name of the RAID controller cards that Dell sells. Such a controller can present each disk to the
    operating system on its own (a "non-RAID" mode) or combine disks into RAID volumes.

[^percentile]: A percentile describes how a set of measurements is spread: p99 is the value that 99 % of the
    measurements stay below. For latency, the p99 shows the slow cases that an average hides.

[^perf]: perf is the Linux profiling tool. It samples where a program or the kernel spends CPU time and reads the
    processor's hardware counters.

[^pgp-mime]: PGP/MIME is the standard way to put OpenPGP-encrypted or signed content into an email message, as separate
    parts of a MIME message, so that attachments and character sets work. Here: AzMail signs and encrypts as PGP/MIME
    before the relay (6.3).

[^pid-1]: PID 1 is the first process that the Linux kernel starts. It runs for as long as the system runs and starts
    everything else.

[^pkce]: PKCE (Proof Key for Code Exchange) is an extension of the OAuth sign-in flow. The app that starts a sign-in
    creates a one-time secret, the verifier, and must present it when it finishes, so that a stolen authorization code
    is useless to anyone else.

[^pktgen]: pktgen is a packet generator built into the Linux kernel. It sends very large numbers of network packets at
    high rates, which is used to test network software and equipment under load.

[^placement-group]: A placement group (PG) is a fixed bucket to which objects are assigned by name or hash; each
    bucket as a whole is then mapped to a set of disks or servers. Mapping buckets instead of single objects keeps the
    placement table small and makes rebalancing manageable. Here: the design uses 16,384 placement groups.

[^point-in-time-restore]: A point-in-time restore brings data back to its state at a chosen earlier moment, instead of
    to the state of the latest backup.

[^pop3]: POP3 (Post Office Protocol version 3) is an older mail protocol with which a mail program downloads messages
    from a server, usually to keep them on one computer. Here: POP3 in AzMail's bridge is still to be added (6.3).

[^port-25]: Port 25 is the network port on which mail servers hand email to each other using SMTP. Many hosting and
    network providers block outgoing connections to it by default to limit spam, so a customer often has to ask the
    provider to unblock it.

[^port-mapping]: Port mapping is a request that a program sends to its home router, with a protocol such as UPnP,
    NAT-PMP or PCP (Port Control Protocol), to open a public port that forwards incoming connections to it. Here: a home
    node's port mapping reports its public address (2.21).

[^port-scanner]: Port scanners such as nmap and masscan probe the network addresses and ports of a machine to find out
    which services answer.

[^ports-and-adapters]: In a ports-and-adapters design the core of a program defines ports, which are interfaces for
    everything outside it, such as a clock, a database or the network. Adapters connect the ports to a concrete
    environment. Here: each service has one core with ports and several adapters, and the core runs in tests with fake
    ports (6.2).

[^posix]: POSIX is the family of standards for Unix-like operating systems. macOS and Linux follow it; Windows does not.

[^post-quantum]: Post-quantum cryptography means algorithms designed to stay secure against attackers who have large
    quantum computers, which could break today's widely used public-key algorithms such as elliptic-curve key exchange.
    Because encrypted traffic can be recorded now and decrypted later, systems start using a post-quantum key exchange
    early, usually combined with a classical one.

[^power-loss-protection]: An SSD with power-loss protection has capacitors that keep it powered long enough to finish
    writing data that it has already acknowledged when the power fails. Without them, such data can be lost or
    corrupted.

[^preflate]: Preflate is a library that analyses data compressed with the deflate algorithm, which is used inside PDF,
    ZIP and Office files, and stores the small amount of information needed to rebuild the exact original compressed
    bytes. This lets a system unpack such data, compress it better and later restore the original byte for byte. Here:
    the whole-file transform for JPEG, PDF and Office files goes through azlin-compress/preflate.

[^preshared-key]: A preshared key is a secret that both sides already hold before they connect and that they mix into
    the key agreement as an extra layer of protection. It adds protection even if the public-key part of the key
    agreement were broken.

[^principal]: In security, a principal is any identity that can be given rights and be held accountable for actions: a
    person, a device or a program. Access rules are written in terms of principals. Here: a member of an account is a
    person or an app principal (`kind = app`) (1.3).

[^private-key-jwt]: `private_key_jwt` is a way for an application to prove its identity to an OpenID Connect provider:
    it signs a short token (a JWT) with its private key instead of sending a shared secret. The provider checks the
    signature with the application's public key.

[^privilege-escalation]: Privilege escalation is an attack or a bug through which a user or program gains rights it
    was not given, for example an ordinary user acting as an administrator. Tests for it try to perform actions that
    must be refused.

[^procfs]: /proc is a virtual file system of the Linux kernel. Reading its files returns live information about the
    system, such as network, CPU and disk counters. Here: the kernel's counters are read from `/proc` (4.3).

[^proof-of-work]: A proof of work is a small calculation that a client must do and show before a request is accepted.
    It costs a normal user little, but it makes sending requests in bulk expensive. Here: a small proof of work per
    signup limits mass account creation on a `free` cluster (2.4).

[^protected-headers]: Protected headers are a convention that copies the subject and other headers into the encrypted
    part of an email, so that the visible outer headers can hide them. Only mail programs that support the convention
    show the real values. Here: protected headers hide the subject (6.3).

[^proton]: Proton is a company that offers Proton Mail, an email service with built-in end-to-end encryption that also
    works with OpenPGP. Here: a provider known to decrypt automatically, such as Proton, counts as evidence for
    automatic encryption (6.3).

[^pseudonymous-id]: A pseudonymous identifier is an opaque or random id that stands in for a real identity. It does not
    name a person directly, but whoever holds the mapping from the id to the person can still link the two. Here: member
    ids in the registry are pseudonymous (5.15).

[^psi]: Pressure stall information (PSI) is a Linux kernel feature that reports how much time tasks spend waiting
    for a resource such as the CPU. In `/proc/pressure/cpu`, the line `some` gives the share of time in which at
    least one task waited, and `avg60` is its average over the last 60 seconds. Here: `cpu_pressure` comes from this
    file (4.3).

[^pstore]: pstore (persistent store) is a Linux kernel feature that saves the messages of a kernel crash (panic) in
    memory or storage that survives a reboot, so that they can be read after the next boot. Here: the kernel keeps
    its panic output in reserved memory this way (4.1).

[^ptr-record]: A PTR (pointer) record is a DNS record that maps a network address back to a name (reverse DNS).
    Receiving mail servers often check that the address of a sending mail server has a matching PTR record.

[^punycode]: Punycode is an encoding that writes internationalized domain names, which contain non-ASCII letters, with
    ASCII characters only, for example with the prefix `xn--`. It is the form in which look-alike domains made from
    foreign letters travel through the domain name system.

[^pure-function]: A pure function returns a result that depends only on its inputs and has no side effects, so every
    machine that runs it on the same input gets the same output. Systems use pure functions when many replicas must
    compute identical results independently.

[^push-notification]: A push notification is a short message that a server sends to a phone through the phone
    platform's own delivery service (Apple's or Google's), so that the phone can be alerted without an app keeping a
    connection open. This is how a message can reach the phone even when the app is not running. Here: traffic to
    Azlin's push relay goes over `azlin/1` (1.2).

[^push-token]: A push token is an identifier that the operating system's push service, such as Apple's or Google's,
    issues for one app on one device. A server gives it to that service to deliver a notification to the device. Here: a
    push token is kept sealed to the push relay's key.

[^qdisc]: A qdisc (queueing discipline) is the Linux component that decides in which order and how fast the packets
    waiting on a network interface are sent. The `prio` qdisc has several priority bands and always sends the packets of
    a higher band first.

[^qemu]: QEMU is an open-source emulator and virtualizer that runs whole virtual computers on another computer.
    Developers use it to test an operating-system image without real hardware.

[^quarantine-mark]: A quarantine mark is a flag that the operating system attaches to files that came from outside,
    such as downloads: the `com.apple.quarantine` attribute on macOS and the Mark of the Web on Windows. The system's
    own checks, Gatekeeper on macOS and SmartScreen on Windows, use the flag to inspect the file before it runs for
    the first time. Here: a program, script or macro document changed by a device that is not the user's own gets the
    mark.

[^quic]: QUIC is a network transport protocol that runs over UDP and has TLS 1.3 encryption built in. It offers several
    independent streams on one connection, fast connection setup and recovery from packet loss without blocking other
    streams, and it is the basis of HTTP/3. Here: clients connect to nodes over QUIC with TLS 1.3.

[^quic-initial]: An Initial is the first packet that a client sends to start a QUIC handshake.

[^quic-packet-headers]: QUIC packets have one of two header forms: a long header, used while a connection is being set
    up, and a short header, used for the rest of the connection. The long header carries both connection IDs in full.

[^quic-retry]: In QUIC, a Retry packet is sent by a server that wants to be sure that the client really owns its
    source address before the server spends resources on it: the client must repeat its first packet with a token from
    the server. It limits the damage of spoofed or flooding handshakes at the cost of one extra round trip.

[^quinn]: quinn is an open-source implementation of the QUIC protocol in Rust.

[^quorum]: A quorum is the minimum number of approvals or participants that must agree before an action counts. Systems
    use a quorum so that no single person or device can make a sensitive change alone. Here: the policy field
    `admin_quorum` sets how many admins must sign certain changes.

[^raft]: Raft is a consensus algorithm that lets several servers keep an identical, ordered log of changes even when
    some servers fail or the network splits. One server is the leader and accepts changes; a change counts once a
    majority of the servers (the voters) have stored it. Systems use it to replicate important state such as a database
    safely. Here: the metadata group is a Raft group of 1, 3 or 5 voters (2.4).

[^raid]: RAID (redundant array of independent disks) combines several disks into one logical volume, with mirroring or
    parity, so that the volume survives the loss of a disk. The RAID layer hides the single disks from the operating
    system.

[^range-based-set-reconciliation]: Range-based set reconciliation is a method by which two parties holding large sets
    of items work out which items each one lacks: they compare summaries (fingerprints) of ranges of the sorted sets
    and split only the ranges that differ. It needs little network traffic when the sets are almost equal.

[^raw-public-key-tls]: Raw public keys in TLS let two sides authenticate each other with bare public keys instead of
    certificates. "Mutual" means that both sides prove their key.

[^rbac]: Role-based access control (RBAC) gives permissions to roles, and people get access by being assigned roles
    instead of receiving permissions one by one. A role such as "editor" or "admin" bundles what its holder may do.

[^read-ahead]: Read-ahead is the operating system's habit of reading more of a file than a program asked for, in the
    hope that the following data is needed next. The setting `read_ahead_kb` gives the number of kilobytes it reads
    ahead on a disk.

[^recorded-fixtures]: A recorded fixture is a saved copy of real input, for example a provider's API response, that
    tests replay so that they do not have to call the real service.

[^reed-solomon]: Reed-Solomon is a family of erasure codes. From k data pieces it computes m parity pieces, so that any
    k of the k + m pieces are enough to rebuild the data. Storage systems use it to survive lost disks or nodes with
    much less extra space than full copies need.

[^registrable-domain]: A registrable domain is the part of a host name that can be registered with a domain registry:
    the name directly below a public suffix such as `.com`. Its owner can create any number of hosts below it. Some
    blocklists list a registrable domain as a whole, which then affects every host below it. Here: `azlin.io` is the
    registrable domain, and `drive.azlin.io` is a host below it (5.12).

[^remote-attestation]: Remote attestation lets a machine prove to another party which software it started with: a
    hardware security chip signs a record of measurements taken while the machine booted, and the other party checks the
    signature and compares the measurements with expected values. Here: `hello` carries an `attestation` field (5.15).

[^rendezvous-hashing]: Rendezvous hashing, also called highest-random-weight hashing, chooses among candidates by giving
    each candidate a pseudo-random score for the item and taking the highest one; weights scale the scores. When a
    candidate joins or leaves, only the items that scored highest on that candidate move.

[^rendezvous-service]: A rendezvous service is a meeting point where two parties find each other and exchange the
    details they need to connect; the connection itself does not pass through it. Here: the public meet service does
    rendezvous only (8.4).

[^reparse-point]: A reparse point is how the Windows file system NTFS marks a special entry, such as a symbolic link or
    a junction (a link to a folder). Opening it normally follows the link to its target unless the program asks not to.

[^reproducible-build]: A reproducible build is one in which building the same source with the same inputs always gives
    exactly the same bytes, so that anyone can rebuild a program and check that a published binary matches its source.

[^resumption-ticket]: A session resumption ticket is a small piece of data that a server hands to a client after a
    secure connection is set up. The client can present it later to resume the session without a full new handshake.

[^reuseport]: SO_REUSEPORT is a socket option that lets several sockets, for example one per worker thread, listen on
    the same port; the kernel spreads incoming packets or connections over them, and a BPF program can choose which
    socket gets a packet.

[^reverse-geocoding]: Reverse geocoding turns map coordinates, such as the position stored in a photo, into a place name
    such as a city. Offline reverse geocoding does this with a database on the device, without asking an online service.

[^rfc]: An RFC (Request for Comments) is a numbered document of the Internet Engineering Task Force that specifies an
    internet protocol or format.

[^ring-buffer]: A ring buffer, or ring, is a fixed-size buffer in which new entries overwrite the oldest ones once
    it is full, so that it always holds the most recent history.

[^ristretto255]: Ristretto255 is a way of using the Curve25519 elliptic curve as a group of prime order, which removes
    some pitfalls of the raw curve and makes many cryptographic protocols simpler and safer to implement.

[^root-certificates]: A TLS client decides whether to trust a server's certificate by following its signatures up to
    a root certificate that the client already trusts. A CA file is a file that lists the trusted certificate
    authorities (CAs), and a pinned hash accepts only a certificate or key with a given fingerprint.

[^rosenpass]: Rosenpass is a key-exchange protocol and program that adds post-quantum protection to WireGuard: it runs
    alongside WireGuard and keeps supplying fresh preshared keys.

[^roughtime]: Roughtime is a protocol in which servers give signed time answers, so that a client can check several
    servers against each other and can prove that a server gave a wrong time. A system uses it to detect a clock that
    was moved by mistake or by an attacker.

[^round-robin]: Round robin serves several senders or queues in turn, one item each, so that no single one can take all
    the capacity. Here: the leader fills each batch round robin over accounts (2.4).

[^rpc]: A remote procedure call (RPC) lets a program call a function that runs on another machine as if it were a
    local call: the caller sends the arguments over the network and gets the result back.

[^rpgp]: rPGP is an implementation of OpenPGP written in Rust. It is published as the `pgp` crate, which programs can
    use as a library. Here: AzMail uses rPGP (6.3).

[^rpm-test]: RPM (round trips per minute) is a measure of how responsive a network connection stays while it is busy:
    the number of request-and-reply round trips that complete per minute under load. A low value means the line
    suffers from bufferbloat, the delay that builds up in overfull queues.

[^rss]: RSS (receive-side scaling) is a network-card feature that spreads incoming packets over several receive queues
    by a hash of their addresses and ports, so that several CPU cores can process them in parallel. All packets of one
    flow go to the same queue.

[^rust-panic]: In Rust, a panic is an abrupt stop of the program caused by an error the code did not handle, for
    example calling `unwrap` on a missing value, reaching a `todo` placeholder, or indexing a slice outside its range.
    Projects can forbid such calls with lint rules, so that bad input has to be handled as an ordinary error instead
    of ending the program.

[^rust-trait]: A trait is the way Rust describes a set of operations that different types can provide. Code written
    against a trait works with any type that implements it, for example a real database in production and a fake one in
    tests. Here: the ports of a service core are traits (6.2).

[^rustls]: rustls is a TLS library written in Rust. It is a memory-safe alternative to C libraries such as OpenSSL, and
    it lets the application choose the underlying cryptography library (the provider).

[^s-mime]: S/MIME is a standard for encrypting and signing email with certificates. A certificate, issued by a
    certificate authority, binds a public key to an email address. Many mail programs support it.

[^s3]: S3 (Simple Storage Service) is the object-storage service of Amazon Web Services. Its HTTP interface is imitated
    by many storage products, so many programs can talk to any of them.

[^s3s]: s3s is a Rust library for answering S3 requests on the server side. S3 is the object-storage interface of Amazon
    Web Services. Here: the node's S3 path uses `s3s` until `azlin/1` lands, and it is then deleted (2.5).

[^samba-ad]: Samba is open-source software that, among other things, can run an Active Directory-compatible domain
    controller on Linux.

[^saml]: SAML (Security Assertion Markup Language) is a standard with which a company's identity provider tells another
    application who a user is, using signed XML documents.

[^sans-io]: A sans-io design keeps the rules of a protocol or program in code that does no input or output itself. The
    caller passes in requests and events and carries out the effects that the code returns. This makes the logic easy to
    test and lets the same code run in different environments. Here: each service has one sans-io Rust core that holds
    every rule and decision (6.2).

[^scep]: SCEP (Simple Certificate Enrollment Protocol) is a protocol with which devices request certificates from a
    company's certificate authority automatically. Device-management systems use it to give each managed device its
    own certificate.

[^schema-migration]: A schema migration is a versioned change to the structure of a database: its tables, columns and
    indexes. "Forward-only" means that a migration is never undone and a mistake is fixed by the next migration. In the
    "expand, switch, contract" pattern, new structures that old code ignores are added first, the code is switched, and
    the old structures are removed in a later release.

[^scim]: SCIM (System for Cross-domain Identity Management) is a standard protocol with which an identity provider
    creates, updates and removes user accounts and groups in other applications automatically.

[^script-kiddie]: "Script kiddie" is slang for an attacker with little skill who uses ready-made tools and scripts
    instead of understanding the system.

[^scrub]: A scrub is a background check that reads stored data and verifies it against its checksums to find silent
    corruption, so that damaged copies can be repaired from healthy ones.

[^scsi]: SCSI is a long-established command set for storage devices, and SAS (Serial Attached SCSI) disks use it.
    Besides data, it offers log pages with error counters and a defect list, and vital product data (VPD) pages that
    describe the device's features.

[^sealed-box]: A sealed box encrypts a message to a recipient's public key using a fresh, throwaway (ephemeral) key
    pair, so that only the recipient can open it and the sender cannot read it again afterwards.

[^sealed-object]: To seal data is to encrypt it so that only a holder of the right key can read it. A sealed object is a
    stored object whose content was encrypted this way before it was stored. Here: the storage layer stores sealed
    objects.

[^secure-enclave]: The Secure Enclave is a separate security processor in Apple's phones and computers. It stores
    private keys so that they can be used but never read out, and it can require a fingerprint or a face scan before
    it uses them.

[^sender-header]: In an email message the `Sender` header names the agent who actually submitted the message when this
    is not the person named in the `From` header, for example an assistant sending on behalf of someone else.

[^sendfile]: `sendfile` is a Linux system call that copies data from a file straight to a network socket inside the
    kernel, without passing it through the program's own memory.

[^sending-relay]: A sending relay is a mail server that takes outgoing email from a sender and delivers it onward to the
    recipients' mail servers on the sender's behalf. Here: the sending relay is Cloudflare's Email Service, except that
    a business sends through Stalwart or a typed SMTP relay provider instead (8.1).

[^service-worker]: A service worker is a script that a web browser runs in the background for a website. It sits between
    the page and the network and can answer requests itself, for example from a cache, and it stays installed after the
    page is closed.

[^setuid]: The setuid and setgid bits make a program run with the rights of its file's owner or group, and the sticky
    bit on a folder limits who may delete entries in it. Such special permission bits are a security risk if an
    untrusted party can set them.

[^sha-256]: SHA-256 is a cryptographic hash function that turns any data into a 256-bit (32-byte) fingerprint. Even a
    tiny change in the data gives a completely different fingerprint.

[^shamir-secret-sharing]: Shamir's secret sharing splits a secret into several shares so that a chosen number of them
    (the threshold) can reconstruct the secret, while fewer reveal nothing about it. A "2-of-3" split means that any two
    of the three shares suffice. Systems use it to spread trust or to build recovery from trusted contacts.

[^shoe-shining]: Shoe-shining is what a tape drive does when data arrives or leaves slower than the tape moves: it stops,
    winds back and starts again, over and over (each stop is a back-hitch). It wears the tape and the heads and
    makes the transfer far slower. Here: the staging disk beside the drive prevents it (2.22).

[^simd]: SIMD (single instruction, multiple data) means a processor instruction that works on several values at once,
    for example 16 or 64 bytes per instruction. Libraries use SIMD to speed up data-heavy work such as hashing and
    erasure coding.

[^siphash]: SipHash is a fast keyed hash function designed for short inputs; it is often used as a message
    authentication code for short messages. SipHash-2-4 is its common variant. Here: the gate's tag uses SipHash-2-4
    (3.5).

[^smart]: SMART (Self-Monitoring, Analysis and Reporting Technology) is the health data that hard disks and SSDs report
    about themselves, such as error counts and reallocated sectors. A disk that fails its SMART self-check is likely to
    fail soon.

[^smartscreen]: SmartScreen is a Windows feature that checks downloaded programs and files against reputation data and
    warns the user about unknown or unsafe ones.

[^smime]: S/MIME (Secure/Multipurpose Internet Mail Extensions) is a standard for signing and encrypting email with
    certificates issued by certificate authorities. Many business and government mail programs support it. Here: AzMail
    reads, verifies and decrypts S/MIME (6.3).

[^smoltcp]: smoltcp is a TCP/IP network stack written in Rust that runs inside a program, without help from the
    operating system's network code.

[^smr]: SMR (shingled magnetic recording) disks overlap their data tracks like roof shingles to store more on a disk.
    Writing into existing data forces them to rewrite neighbouring tracks, so sustained writes are slow. DM-SMR means
    that the disk manages this by itself and hides it from the computer.

[^smtp]: SMTP (Simple Mail Transfer Protocol) is the standard protocol for sending email, both from mail programs to
    mail servers and between mail servers. A mail server that accepts a message with SMTP delivers it onward until it
    reaches the recipient's server.

[^smtp-data-stage]: An SMTP conversation has stages: the sender names itself and the recipients, then sends the message
    content with the DATA command. A mail server can call another program, a hook, at a stage such as DATA and act on
    its answer. Here: Stalwart's MTA hook at the DATA stage is the default path of `azlin-deliver` (6.3).

[^smtp-reply-codes]: SMTP answers begin with a three-digit code. A code starting with 2, such as 250, means that the
    message was accepted. A code starting with 4, such as 451, is a temporary failure, after which the sender keeps the
    message and tries again later. A code starting with 5 is a permanent failure, and the sender normally returns a
    bounce message. Here: after the storage receipt Stalwart tells the sender 250, and on a storage failure it answers
    451 (6.3).

[^snapshot]: A snapshot is a saved copy of the state of a system at one moment. A new or recovering member can start
    from a snapshot instead of replaying the whole history of changes.

[^softirq]: A softirq is a piece of work that the Linux kernel runs right after a hardware interrupt, outside the
    interrupt itself; network packet processing is done mostly in softirqs. The share of CPU time spent in softirqs
    shows how much of the CPU the packet handling uses.

[^sparse-file]: A sparse file stores long runs of zero bytes without using disk space for them. It reports its full size
    but occupies less space.

[^spf]: SPF (Sender Policy Framework) is a DNS record in which a domain lists the servers that are allowed to send email
    for it, so that receivers can check a message's sender. An include entry in that list tells receivers to trust
    another domain's list as well.

[^sqld]: sqld is the server program of libSQL: it makes a SQLite-compatible database available over the network.

[^sqlite]: SQLite is a small SQL database that works as a library inside a program and keeps a whole database in one
    file.

[^srgb-output-intent]: An output intent in a PDF names the colour space in which the document is meant to be shown; sRGB
    is the standard colour space of screens.

[^ssh]: SSH (Secure Shell) is a protocol for logging in to another computer over the network and running commands there,
    with the connection encrypted.

[^sso]: Single sign-on (SSO) lets a user sign in once at an identity provider and then use several services without
    separate passwords; the services trust the provider's statement of who the user is. Companies use it to manage
    access in one place.

[^stalwart]: Stalwart is an open-source mail server program that can receive and send email for a domain.

[^standard-contractual-clauses]: Standard contractual clauses are contract terms approved by the European Commission.
    When personal data is transferred to a country outside the EU, the parties can use them as a legal basis for the
    transfer.

[^storage-box]: A Storage Box is a rented network file store offered by the hosting provider Hetzner. Here: the off-site
    copy is kept on Storage Boxes.

[^straw2]: straw2 is the weighted selection method of Ceph's CRUSH algorithm. Every candidate, such as a disk, draws a
    pseudo-random number from a hash of the item and scales it by the candidate's weight, and the candidate with the
    highest draw wins. Changing one candidate's weight then moves data only to or from that candidate.

[^strongbox]: StrongBox is the name of Android's hardware-backed key store that runs on a separate, tamper-resistant
    security chip instead of the phone's main processor. An app can ask for a key to be created and kept there, so that
    the private key can be used but never read out.

[^stun]: A STUN server (Session Traversal Utilities for NAT) tells a device which public address and port the internet
    sees for it, so that the device can pass that address to a peer for a direct connection. Here: calls in the browser
    use no STUN servers of Azlin's own (6.4).

[^subrequest]: A subrequest is an outgoing request that a Worker makes while it handles one incoming request or event.

[^subresource-integrity]: Subresource Integrity (SRI) lets a web page list the expected cryptographic hash of each
    script or file it loads. The browser refuses to use a file whose hash does not match, so a changed file does not
    run.

[^symlink]: A symbolic link (symlink) is a special file that contains the path of another file or folder. A program that
    opens it normally reaches the target, which can lie outside the folder in which the link sits.

[^syn-cookies]: SYN cookies are a way for a server to survive a flood of half-open TCP connections: it encodes the
    connection state into its reply instead of storing it, and creates the connection only when a valid answer comes
    back.

[^sync-vs-async-replication]: In synchronous replication a write is acknowledged only after the copy has also stored it,
    so no acknowledged write is lost if the primary fails, at the price of slower writes. In asynchronous replication
    the write is acknowledged as soon as the primary has it and the copy follows a little later, so a failure can lose
    the most recent writes.

[^synproxy]: SYNPROXY is a Linux firewall feature that answers new TCP connection attempts itself and passes only those
    that complete the handshake on to the real server, which protects the server from SYN floods.

[^sysctl]: sysctl settings are the run-time parameters of the Linux kernel, for example for networking. They can be read
    and changed without rebuilding the kernel.

[^systematic-code]: In a systematic erasure code, the original data pieces are stored unchanged as part of the coded
    output, next to the extra parity pieces. The data can then be read without decoding as long as the data pieces are
    available. Here: with 4+2, positions 0-3 are data (2.7).

[^tantivy]: tantivy is a full-text search library written in Rust. It builds an index of the words in documents so that
    searches are fast. Here: each device uses tantivy for full-text search (6.7).

[^tape-library]: A tape library is a cabinet with slots for cartridges, one or more drives and a robot that carries a
    cartridge from its slot to a drive. Here: one library per location holds one copy of every bundle (2.22).

[^tc]: tc (traffic control) is the Linux tool and subsystem for shaping, scheduling and filtering network traffic. Its
    "ingress" hook sees packets as they arrive on a network device.

[^tc-netem]: `tc` is the Linux traffic-control tool. Its netem module adds artificial delay, loss and reordering to a
    network interface, and tbf (token bucket filter) limits a link's rate; together they make a test link behave like
    a slow or unreliable real one.

[^tcp]: TCP (Transmission Control Protocol) is the standard internet protocol that delivers a reliable, ordered stream
    of bytes between two programs; web pages, mail and most databases use it. A TCP listener is a program or port that
    waits for incoming TCP connections.

[^tcp-congestion-control]: TCP congestion control is the algorithm by which a TCP sender decides how fast to send. The
    Linux kernel offers several algorithms as modules (for example Cubic and BBR) and uses one of them by default.

[^tcp-nodelay]: TCP_NODELAY is a socket option that turns off Nagle's algorithm, which otherwise delays small writes in
    order to combine them into larger packets. Programs set it when small messages must go out at once.

[^telemetry]: Telemetry is data that software sends automatically to its maker or operator about how it is used or how
    it is running, such as usage counts or crash reports. Operators use it to find faults and to measure usage; it can
    also reveal information about users.

[^tenant]: A tenant is one customer or account of a system that serves many customers at once. A tenant mix is a test
    workload made of several kinds of tenants running together.

[^test-oracle]: A test oracle is a trusted, usually simple, reference implementation whose answers are taken as correct,
    so that the results of the real program can be compared with them. Here: the reference engine is a Python oracle
    that handles one pass at a time.

[^test-vector]: A test vector is a fixed input together with the output that a cryptographic algorithm must produce
    for it. Independent implementations are checked against the same vectors to show that they agree.

[^three-way-merge]: A three-way merge combines two changed versions of the same data by comparing both with their common
    ancestor version, so that it can tell which side changed what. Version-control systems use it.

[^threshold-decryption]: Threshold decryption splits a decryption key into shares held by different parties, so that
    any set of at least a chosen number of them, the threshold, can decrypt together while fewer cannot. Each party
    applies its own share to produce a partial result, and the partial results are combined, so the whole key never
    has to exist in one place. Here: the escrow key is opened this way (envelope alg 7).

[^threshold-shares]: A 2-of-3 split divides a secret into three shares so that any two of them can rebuild it, while one
    alone cannot. The secret then survives the loss of one share, and no single holder can use it. Here: the release
    key's backup shares are kept on the paired phone, in a sealed file in a safe and on paper, and the payments key is
    kept the same way.

[^tls]: Transport Layer Security (TLS) is the protocol that encrypts and authenticates network connections, for example
    HTTPS. A connection starts with a handshake in which the two sides agree on keys using a key exchange, so nobody on
    the network can read or change the traffic. Version 1.3 is the current version of the protocol.

[^tls-inspection]: Some companies decrypt and inspect their employees' TLS traffic at a gateway, using a certificate
    of their own that the company's devices trust. This inspection can break applications that pin the server's real
    certificate, and it can weaken security because the gateway sees the traffic in clear text.

[^tls-rpt]: TLS-RPT (TLS Reporting) lets a domain ask sending mail servers to send it reports about failures to deliver
    mail to it over encrypted TLS connections.

[^tmpfs]: tmpfs is a Linux file system that lives in memory, so its files use RAM and the folder is often small.

[^toctou]: TOCTOU (time of check to time of use) is a class of bugs in which a program checks something, for example
    that a path is an ordinary file, and acts on it later, while an attacker has changed it in between.

[^token-bucket]: A token bucket is a rate limiter: tokens are added at a fixed rate up to a maximum, and each unit of
    work spends tokens. Work can therefore run in short bursts, but over time not faster than the refill rate. Here:
    each disk has a token bucket for background input and output.

[^tokio]: tokio is the most widely used asynchronous runtime for the Rust language: it runs many tasks on a pool of
    threads and provides network input and output and timers. Here: noq runs on tokio, and no disk I/O goes through
    tokio's shared blocking pool.

[^tokio-hyper-axum]: Tokio is an asynchronous runtime for Rust, which runs many network tasks at the same time. hyper is
    an HTTP library for Rust, and axum is a web framework built on hyper and Tokio. Here: the `native` adapter wraps
    tokio, hyper/axum, SQLite or libsql, and noq (6.2).

[^tombstone]: A tombstone is a record that an item was deleted. Sync systems keep tombstones so that other copies can
    tell a real deletion from an item that was simply never there or was lost.

[^tor]: Tor is an anonymity network: traffic is sent through several relays run by volunteers, so that no single relay
    knows both who sends the traffic and where it goes. It trades speed for anonymity, so it suits small amounts of
    traffic better than bulk transfers.

[^torn-write]: A torn write happens when a write to a disk is only partly completed, for example because power fails in
    the middle, so that the disk holds a mix of old and new data. Software that must not lose data has to recover from
    such a half-finished write.

[^totp]: A TOTP (time-based one-time password) is a short code, usually six digits, that an authenticator app computes
    from a shared secret and the current time. It typically changes every 30 seconds.

[^touch-id]: Touch ID is the fingerprint sensor of Apple computers and phones. A program can ask the operating system to
    release a stored key or to confirm an action only after the user presents a fingerprint. Here: AzCtl signs a map
    version with the map key from the Keychain after Touch ID (2.2).

[^tpm]: A TPM (Trusted Platform Module) is a security chip, or a firmware equivalent, in a computer. It keeps keys
    that cannot be copied out and can prove to a remote party, by key attestation, that a key lives in genuine
    hardware.

[^tracking-pixel]: A tracking pixel is a tiny remote image placed in an email or web page. When the reader's program
    loads it, the sender's server learns that the message was opened, when, and from which network address.

[^transparency-log]: A transparency log is a public, append-only list of records that anyone can check. A change to an
    old entry can be detected. Here: every signed release (node images, the Workers deployed onto customers' accounts,
    the `drive.azlin.io` bundle, the apps) is appended to Azlin's public log (2.20).

[^trim]: TRIM (called discard in Linux) is a command with which the operating system tells a disk which blocks no longer
    hold data, so that the disk can reclaim them. Here: a rotational disk that reports TRIM is refused as probably
    drive-managed SMR, and mkfs does not run a discard pass on CMR hard disks.

[^trust-anchor]: A trust anchor is a public key that is trusted from the start; other keys and signatures are accepted
    only when they can be traced back to it.

[^trust-on-first-use]: Trust on first use (TOFU) means that a client accepts and remembers the identity or key it sees
    the first time it connects, and later warns if it changes. The very first contact is not authenticated.

[^ttl]: Time to live (TTL) is a number attached to a piece of data that says how long it may be kept or cached before it
    must be refreshed. For a DNS record it is the number of seconds that a resolver may reuse the answer.

[^tun-device]: A TUN device is a virtual network interface: packets that the operating system sends to it are handed to
    a program, and packets that the program writes to it appear as if they had arrived from a network. VPN programs use
    it.

[^turmoil]: turmoil is a testing library for distributed systems written in Rust: it simulates a network of several
    machines inside one process, with controllable delays, message loss and partitions. Tests can then run many
    simulated machines quickly and repeat the same failures.

[^turn]: TURN (Traversal Using Relays around NAT) is a protocol for relaying data through a public server when two
    devices behind NATs cannot connect directly. It is the fallback when a direct connection is impossible.

[^turso]: Turso is a hosted database service that is built on libSQL, a fork of SQLite.

[^txt-record]: A TXT record is a DNS record that holds free text. Domains use TXT records to publish small pieces of
    data that anyone can look up, such as mail policies or keys. Here: the cluster's TXT records reveal only the seeds
    (5.15).

[^ubl]: UBL (Universal Business Language) is an XML format for business documents such as invoices, standardized by
    OASIS. It is another syntax that can carry an EN 16931 invoice.

[^udp]: UDP (User Datagram Protocol) sends individual packets without first setting up a connection and without
    guaranteeing delivery or order. Protocols that want their own loss handling, such as QUIC, are built on top of it.
    Here: the storage nodes are UDP only (diagram in section 1).

[^ug]: UG (haftungsbeschraenkt), short for Unternehmergesellschaft, is a German form of limited-liability company
    that can be founded with very little starting capital.

[^ula]: A ULA (unique local address) is an IPv6 address from a private range that is used inside an organization and not
    routed on the public internet. A /128 is a single address.

[^unc-path]: A UNC (Universal Naming Convention) path is a Windows path that names a network share, written like
    `\\server\share\file`.

[^unicode-normalization]: Unicode can write the same visible text in more than one way. In normalization form C (NFC) a
    letter such as e with an acute accent is one character; in form D (NFD) it is a base letter plus a combining mark.
    Programs that compare names byte by byte see the two forms as different names.

[^universal-links]: Universal links (on Apple systems) and app links (on Android) let an ordinary web address open
    directly in an installed app instead of in the browser, when the app has registered for that address. If the app is
    not installed, the address opens in the browser.

[^unix-file-mode]: Unix file permissions are written as an octal number. 0600 means that the owner can read and write
    the file and nobody else has any access; 0700 additionally lets the owner run it or, for a folder, open it.

[^upnp]: UPnP (Universal Plug and Play) is a family of protocols with which devices on a local network find and
    configure each other, including asking a home router to open a port. Its control requests are sent as HTTP over
    TCP. Here: UPnP is not used for port mapping (2.2).

[^url-fragment]: The fragment of a web address is the part after the `#` character. Browsers do not send it to the web
    server, so the server never sees it.

[^user-data]: User-data is a text or script that a hosting provider hands to a new server at its first boot, through a
    metadata service or a virtual drive; cloud-init is the usual tool that reads it. The server's operating system can
    read it.

[^vault]: Vault (by HashiCorp) is a server for storing secrets such as keys, passwords and certificates and for
    controlling who may use them.

[^vcf]: A .vcf file uses the vCard format: a standard text format for contacts that contact programs can import and
    export.

[^verapdf]: veraPDF is an open-source program that checks whether a PDF file meets the PDF/A standards.

[^videotoolbox]: VideoToolbox is Apple's low-level framework for hardware-accelerated video encoding and decoding on
    macOS and iOS.

[^virtual-machine]: A virtual machine (VM) is a computer that is simulated in software on a provider's physical
    hardware. Hosting providers rent virtual machines as servers.

[^vision-language-model]: A vision-language model is a neural network that takes an image as input and produces text
    about it, such as a caption.

[^vpn]: A virtual private network (VPN) sends a device's network traffic through an encrypted tunnel to a VPN server, so
    that the websites and services it reaches see the VPN server's address instead of the device's own address.

[^vrf]: A verifiable random function (VRF) is a keyed function whose outputs look random and come with a proof that
    they were computed correctly with the secret key. It can be used, for example, to turn names into labels that
    nobody can guess but that anyone can check.

[^vscode-tasks]: A Visual Studio Code tasks file (`.vscode/tasks.json`) defines commands for the editor. A task with
    `runOn: folderOpen` starts by itself when the folder is opened in the editor.

[^wasi]: WASI (the WebAssembly System Interface) is a standard set of interfaces that lets WebAssembly programs outside
    the browser use operating-system features such as files, clocks, sockets and HTTP. Here: the `component` adapter
    wraps `wasi:http` and `wasi:sockets` (6.2).

[^wasix]: WASIX is an extension of the WebAssembly System Interface (WASI) that lets programs compiled to WebAssembly
    use more operating-system features, such as threads, sockets and processes.

[^wasmcloud]: wasmCloud is an open-source platform for running WebAssembly components and connecting them across hosts
    and clouds. Here: the `component` adapter runs on wasmCloud and Wasmtime but is not planned for deployment (6.2).

[^wasmer]: Wasmer is a runtime that runs WebAssembly programs outside the web browser, inside a sandbox that limits
    what the program can reach on the host computer.

[^wasmer-edge]: Wasmer Edge is a hosting service from Wasmer that runs WebAssembly applications close to users, at the
    edge of the network. Here: the `wasix` adapter runs on Wasmer Edge, where UDP is needed (6.2).

[^wasmtime]: Wasmtime is a standalone runtime for WebAssembly and WASI programs, developed by the Bytecode Alliance.
    Here: the conformance tests run against Wasmtime, and the `component` adapter runs on it (6.2).

[^water-filling]: Water-filling is the way to compute a max-min fair share: raise one common level for all users,
    like water filling vessels of different depths, until the capacity is used up. Users that need less than the
    level get what they need; everyone else is held at the level. Here: a node computes the fair share of its link
    this way (3.8).

[^web-crypto]: The Web Crypto API is the cryptography interface of browsers and of web-style runtimes such as Workers.
    It offers hashing, signatures and encryption that run as native code, which is faster than doing the same work in
    JavaScript. Here: the request key of the mail ingress is used through Web Crypto (6.3).

[^web-worker]: A Web Worker is a script that a web browser runs on a background thread, separate from the page's main
    thread. Pages use it for heavy work, such as cryptography, so that the page stays responsive.

[^webassembly]: WebAssembly (wasm) is a compact binary code format that runs in web browsers and other runtimes at
    near-native speed; `wasm32` is the compilation target for its 32-bit variant. Programs written in languages such as
    Rust can be compiled to it to run in a browser.

[^webauthn]: WebAuthn is the web standard behind passkeys: a service asks the user's authenticator (a phone, a security
    key or a computer's secure hardware) to sign a challenge with a private key that never leaves the authenticator. An
    assertion is such a signed answer, and "user verification" means that the authenticator also confirmed the user, for
    example by fingerprint or PIN.

[^webauthn-prf]: The PRF (pseudo-random function) extension of WebAuthn lets a web page ask a passkey's authenticator
    to compute a keyed pseudo-random function over a value the page provides. The result looks random, is the same
    each time for the same passkey and input, and can be used as a secret key; the passkey's private key never leaves
    the authenticator. Not every browser and authenticator supports it. Here: its output unwraps the browser's device
    key.

[^webcrypto]: WebCrypto is the cryptography interface built into web browsers (the `crypto.subtle` API). A page can
    use it to generate keys and to sign, verify, encrypt, decrypt and hash with the browser's own implementation, and
    it can mark keys as non-extractable. Which algorithms are available differs between browsers.

[^webdav]: WebDAV (Web Distributed Authoring and Versioning) is an extension of HTTP for creating, reading and changing
    files on a remote server. Here: the off-site copy is written to Storage Boxes over WebDAV.

[^webhook]: A webhook is a web request that one service sends to an address of another service when an event happens,
    for example when a payment is confirmed.

[^webkit]: WebKit is the web browser engine of Apple's Safari. On iPhone and iPad, apps show web content through a web
    view that is built on WebKit.

[^webrtc]: WebRTC (Web Real-Time Communication) is the browser standard for audio, video and data calls between
    browsers. It normally needs help from STUN and relay servers to get through routers and firewalls. Here: calls in
    the browser use no WebRTC (6.4).

[^websocket]: WebSocket is a protocol that keeps one connection between a web page and a server open, so that both sides
    can send messages at any time. It starts as an ordinary HTTP request.

[^webtransport]: WebTransport is a web protocol and browser API for exchanging streams and datagrams between a
    browser and a server over an HTTP connection. A datagram is a single message that may be lost and has a maximum
    size. Here: WebTransport datagrams are not used for the relay (3.7).

[^webview]: A webview is a browser component that an application embeds in its own window, so that the application can
    show web pages without opening a separate browser.

[^white-label]: A white-label product is made by one company and offered under another company's own name and brand.
    The second company can sell or run it as if it were its own product.

[^windows-hello]: Windows Hello is the Windows sign-in feature that uses a fingerprint, a face scan or a PIN, with the
    keys held by the computer's security hardware.

[^wireguard]: WireGuard is a VPN protocol, with an implementation in the Linux kernel, that creates encrypted tunnels
    between peers identified by public keys; it has a small code base and is fast. Its optional preshared key adds a
    symmetric secret to the key exchange. Here: nodes talk to each other over WireGuard with ML-KEM preshared keys.

[^wkd]: A Web Key Directory (WKD) publishes OpenPGP public keys on a domain's own web server at a standard address, so
    that a mail program can find a key from an email address. Here: AzWorkspace sets up the WKD on the customer's own
    infrastructure (6.3).

[^wordpress]: WordPress is a widely used open-source system for building websites and blogs. It is written in PHP and
    keeps its content in a database.

[^worker-isolate]: A worker is a small program that a serverless platform runs on demand. An isolate is one lightweight,
    sandboxed instance of such a worker, and many isolates of the same worker can run at the same time. Here: concurrent
    instances such as Worker isolates are the reason app principals use a non-rotating key pair.

[^workerd]: workerd is the open-source runtime on which Cloudflare Workers run. Developers can run it on their own
    machine to test Workers locally. Here: the conformance tests run against workerd locally (6.2).

[^workers-kv]: KV (Workers KV) is Cloudflare's key-value store for Workers: it maps keys to values and serves reads
    quickly from many locations. Here: the `worker` adapter wraps D1 and KV (6.2).

[^workers-rs]: workers-rs is the Rust toolkit for writing Cloudflare Workers. It compiles Rust to WebAssembly and gives
    Rust code access to Worker features such as request handlers, the email handler, D1 and KV. Here: the `worker`
    adapter wraps workers-rs (6.2).

[^wrangler]: Wrangler is Cloudflare's command-line tool for building and deploying Workers.

[^x25519]: X25519 is an elliptic-curve Diffie-Hellman function on Curve25519: two parties each combine their own private
    key with the other's public key and arrive at the same shared secret. Systems use it to agree on keys over an
    untrusted network.

[^xattr]: Extended attributes (xattrs) are extra named metadata that a file system can attach to a file besides its
    name, size and timestamps, for example tags or the origin of a download.

[^xchacha20-poly1305]: XChaCha20-Poly1305 is an authenticated encryption (AEAD) cipher: it encrypts data with the
    XChaCha20 stream cipher and adds a Poly1305 authentication tag that detects any change. It takes a 24-byte nonce,
    long enough that random nonces are safe to use. Here: it encrypts chunks and key envelopes.

[^xdp]: XDP (eXpress Data Path) is a Linux kernel feature that runs a small program on each network packet as early as
    possible, in the network driver, before the normal network stack sees it. Because it can drop or redirect packets
    very cheaply, it is used for fast filtering and for steering traffic.

[^xfs]: XFS is a Linux file system designed for large files and high performance.

[^xmp]: XMP (Extensible Metadata Platform) is an XML format for metadata that is embedded in a file such as a PDF.
    `pdfaid` is the XMP schema in which a PDF/A file states which PDF/A part and level it conforms to.

[^xrechnung]: XRechnung is the German standard for e-invoices as pure XML data, used in particular for invoices to
    public-sector buyers.

[^zero-knowledge]: A zero-knowledge service, in the sense used for storage services, stores only data that is encrypted
    on the users' devices and never holds the keys, so its operator cannot read the content.

[^zitadel]: Zitadel is an open-source identity management system that companies can run themselves or use as a hosted
    service.

[^zscaler]: Zscaler and Palo Alto Networks sell security gateways that a company places between its staff and the
    internet. A gateway of this kind can filter, block or inspect traffic, including encrypted traffic.

[^zstd]: Zstandard (zstd) is a fast lossless compression algorithm with a good compression ratio, widely used for files,
    logs and network data. Here: a chunk is compressed with it when that saves 5 %, and closed team log segments are
    kept zstd-compressed.

[^zugferd]: ZUGFeRD is a German e-invoice format: a PDF that people can read, with the invoice data embedded in it as
    XML. Factur-X is the same format under its French name. A profile is a level of detail; the profiles named in 8.5
    are MINIMUM, BASIC-WL, EN 16931 and EXTENDED.
