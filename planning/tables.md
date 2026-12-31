# Azlin architecture: tables

Every table of the architecture, in section order. The tests read the tables here (`sync-chaos`: the 6.10 blocks; the contract-4 tests of `azlin-proto`: 2.5, 4.1 and 5.12).
`architecture.md` has the readable text. A changed table is changed here and in the
bullets of `architecture.md`. A line that starts with `# R` names the line range of the old `planning/architecture.md`
(commit 622bb55ea) that the tables after it were copied from.

**Contents**

- [1.1 table: who runs what: Azlin, the customer and the user's devices per layer](#11-table-who-runs-what-azlin-the-customer-and-the-users-devices-per-layer-also-in-bullets-in-humanmd)
- [1.3 table: glossary: term, meaning, not to be confused with](#13-table-glossary-term-meaning-not-to-be-confused-with-also-in-bullets-in-humanmd)
- [1.4 table: engineering rules: number, rule, what it means here](#14-table-engineering-rules-number-rule-what-it-means-here-also-in-bullets-in-humanmd)
- [2.2 table: join code fields](#22-table-join-code-fields)
- [2.4 table: the session plane and the account plane](#24-table-the-session-plane-and-the-account-plane)
- [2.4 table: signup policy](#24-table-signup-policy)
- [2.5 table: the verbs, by range](#25-table-the-verbs-by-range-also-in-bullets-in-humanmd)
- [2.5 table: the right of every message](#25-table-the-right-of-every-message-the-rights-are-explained-in-architecturemd)
- [2.5 table: the status codes, their class and what the client does](#25-table-the-status-codes-their-class-and-what-the-client-does-also-in-bullets-in-humanmd)
- [2.5 table: the limits, their defaults and what happens at the limit](#25-table-the-limits-their-defaults-and-what-happens-at-the-limit-also-in-bullets-in-humanmd)
- [2.6 table: the three write modes compared](#26-table-the-three-write-modes-compared-also-in-bullets-in-humanmd)
- [2.8 table: the client optimizations](#28-table-the-client-optimizations-also-in-bullets-in-humanmd)
- [2.8 table: the node optimizations](#28-table-the-node-optimizations-summarised-in-humanmd)
- [2.9 table: the measurement of the home line (macOS networkQuality)](#29-table-the-measurement-of-the-home-line-macos-networkquality-also-in-bullets-in-humanmd)
- [2.9 table: estimated upload times for one user on this line](#29-table-estimated-upload-times-for-one-user-on-this-line-also-in-bullets-in-humanmd)
- [2.11 table: the rules for the default class (4+2), by stage](#211-table-the-rules-for-the-default-class-42-by-stage-also-in-bullets-in-humanmd)
- [2.11 table: what moves when something joins or leaves](#211-table-what-moves-when-something-joins-or-leaves-also-in-bullets-in-humanmd)
- [2.12 table: retries (failure and what happens)](#212-table-retries-failure-and-what-happens)
- [2.13 table: the states a disk tracks per `(pg, position)`](#213-table-the-states-a-disk-tracks-per-pg-position)
- [2.13 table: scrub checks (light, deep, codeword audit)](#213-table-scrub-checks-light-deep-codeword-audit)
- [2.13 table: rebuild time and durability (4+2, 16 TB disks)](#213-table-rebuild-time-and-durability-42-16-tb-disks)
- [2.14 table: admission checks (the disk is refused when)](#214-table-admission-checks-the-disk-is-refused-when)
- [2.15 table: Needle v2 header layout (offset, field, bytes, meaning)](#215-table-needle-v2-header-layout-offset-field-bytes-meaning)
- [2.15 table: XFS and block-layer settings](#215-table-xfs-and-block-layer-settings)
- [2.16 table: `meta.db` tables](#216-table-metadb-tables)
- [2.16 table: garbage: who decides what](#216-table-garbage-who-decides-what)
- [2.16 table: metadata protection (store, where, damage found by, comes back from)](#216-table-metadata-protection-store-where-damage-found-by-comes-back-from)
- [2.17 table: the stages (hardware, rule, survives, does not survive)](#217-table-the-stages-hardware-rule-survives-does-not-survive)
- [2.17 table: healing needs room (fill limits for 1 and 2 dead disks)](#217-table-healing-needs-room-fill-limits-for-1-and-2-dead-disks)
- [2.17 table: stage 0 local rebuild times (no network)](#217-table-stage-0-local-rebuild-times-no-network)
- [2.17 table: stage 0 times over the link](#217-table-stage-0-times-over-the-link)
- [2.18 table: the start server (Dell T640)](#218-table-the-start-server-dell-t640)
- [2.18 table: rebuild times by uplink](#218-table-rebuild-times-by-uplink)
- [2.21 table: storage classes for few disks](#221-table-storage-classes-for-few-disks)
- [2.22 table: classes by medium (class, medium, first byte, placement)](#222-table-classes-by-medium-class-medium-first-byte-placement)
- [2.22 table: `meta.db` tables and columns of the storage media](#222-table-metadb-tables-and-columns-of-the-storage-media)
- [2.22 table: the stages of a transfer (what the bottleneck counters name)](#222-table-the-stages-of-a-transfer-what-the-bottleneck-counters-name)
- [2.22 table: the acceptance checks against the simulated tape drive](#222-table-the-acceptance-checks-against-the-simulated-tape-drive)
- [2.22 table: the defaults of the media rules (all est.)](#222-table-the-defaults-of-the-media-rules-all-est)
- [3.1 table: the surface: what each machine listens on and never does](#31-table-the-surface-what-each-machine-listens-on-and-never-does)
- [3.3 table: where the packet dies, per core or queue (Cloudflare 2018 numbers)](#33-table-where-the-packet-dies-per-core-or-queue-cloudflare-2018-numbers)
- [3.4 table: the layers 0 to 6 of the DDoS floor](#34-table-the-layers-0-to-6-of-the-ddos-floor)
- [3.5 table: the old gist's ideas, judged](#35-table-the-old-gists-ideas-judged)
- [3.6 table: the three traffic classes inside wg0](#36-table-the-three-traffic-classes-inside-wg0)
- [3.7 table: provider research, outbound UDP for running Rust (13 rows)](#37-table-provider-research-outbound-udp-for-running-rust-13-rows-summarized-in-humanmd-with-a-pointer-the-table-is-not-converted)
- [3.8 table: which resource is congested when, and how it is throttled](#38-table-which-resource-is-congested-when-and-how-it-is-throttled-also-in-bullets-in-humanmd)
- [4.1 table: the eight databases (writer, contents, node token, if full or lost)](#41-table-the-eight-databases-writer-contents-node-token-if-full-or-lost-also-in-bullets-in-humanmd)
- [4.1 table: tokens per database and per party](#41-table-tokens-per-database-and-per-party-also-in-bullets-in-humanmd)
- [4.1 table: flows across databases (source of truth, steps, repeat safety, who resumes)](#41-table-flows-across-databases-source-of-truth-steps-repeat-safety-who-resumes-also-in-bullets-in-humanmd)
- [4.3 table: the columns of the node_stats row (source and why)](#43-table-the-columns-of-the-node_stats-row-source-and-why-also-in-bullets-in-humanmd)
- [4.3 table: what is forecast and each threshold](#43-table-what-is-forecast-and-each-threshold-also-in-bullets-in-humanmd)
- [5.2 table: entities](#52-table-entities-also-in-bullets-in-humanmd-without-the-today-column)
- [5.2 table: where state lives](#52-table-where-state-lives-also-in-bullets-in-humanmd)
- [5.3 table: `reg_account` columns](#53-table-reg_account-columns-also-in-bullets-in-humanmd)
- [5.3 table: `reg_device` columns](#53-table-reg_device-columns-also-in-bullets-in-humanmd)
- [5.4 table: `reg_space` columns](#54-table-reg_space-columns-also-in-bullets-in-humanmd)
- [5.5 table: envelope v2 fields](#55-table-envelope-v2-fields-also-in-bullets-in-humanmd)
- [5.7 table: pointer v2 fields](#57-table-pointer-v2-fields-also-in-bullets-in-humanmd)
- [5.9 table: team log entry fields](#59-table-team-log-entry-fields-also-in-bullets-in-humanmd)
- [5.9 table: team log ops and who may sign](#59-table-team-log-ops-and-who-may-sign-also-in-bullets-in-humanmd)
- [5.9 table: the orders of a space's member list and who may sign](#59-table-the-orders-of-a-spaces-member-list-and-who-may-sign)
- [5.10 table: account policy fields and defaults](#510-table-account-policy-fields-and-defaults-also-in-bullets-in-humanmd)
- [5.10 table: the smallest and the largest value of each rule](#510-table-the-smallest-and-the-largest-value-of-each-rule)
- [5.11 table: credential v2 fields](#511-table-credential-v2-fields)
- [5.12 table: link options (group, option, values, strength)](#512-table-link-options-group-option-values-strength)
- [5.13 table: events and their payloads](#513-table-events-and-their-payloads)
- [5.13 table: `watch` levels (level, when, delivery)](#513-table-watch-levels-level-when-delivery)
- [5.13 table: the two kinds of push (kind, for, APNs / FCM, the app)](#513-table-the-two-kinds-of-push-kind-for-apns--fcm-the-app)
- [5.15 table: what each party sees and the target (what, who sees it, target)](#515-table-what-each-party-sees-and-the-target-what-who-sees-it-target)
- [5.15 table: who else sees what: the processor list (party, what it sees, for whom, where and basis)](#515-table-who-else-sees-what-the-processor-list-party-what-it-sees-for-whom-where-and-basis)
- [6.1 table: where each app's data lives (App, Data, Where)](#61-table-where-each-apps-data-lives-app-data-where-also-in-bullets-in-humanmd)
- [6.2 table: the four adapters (what each wraps and where it runs)](#62-table-the-four-adapters-what-each-wraps-and-where-it-runs-also-in-bullets-in-humanmd)
- [6.2 table: which service runs on which adapter, and who runs it](#62-table-which-service-runs-on-which-adapter-and-who-runs-it-also-in-bullets-in-humanmd)
- [6.3 table: the two inbound ingress types the customer owns, and none](#63-table-the-two-inbound-ingress-types-the-customer-owns-and-none-also-in-bullets-in-humanmd)
- [6.3 table: what OpenPGP adds on top of the sealing, with and without it](#63-table-what-openpgp-adds-on-top-of-the-sealing-with-and-without-it-also-in-bullets-in-humanmd)
- [6.4 table: the two meet modes, public and org](#64-table-the-two-meet-modes-public-and-org-also-in-bullets-in-humanmd)
- [6.4 table: org mode access control, question by question](#64-table-org-mode-access-control-question-by-question-also-in-bullets-in-humanmd)
- [6.7 table: the on-device extractors, their output and size](#67-table-the-on-device-extractors-their-output-and-size-also-in-bullets-in-humanmd)
- [6.9 table: Meet service, every column of config, room, peer, knock and nonce](#69-table-meet-service-every-column-of-config-room-peer-knock-and-nonce-summarized-in-bullets-in-humanmd-every-column-is-here)
- [6.9 table: Mail service, every column of config, domain, mailbox, address, send_as, counter and nonce](#69-table-mail-service-every-column-of-config-domain-mailbox-address-send_as-counter-and-nonce-summarized-in-bullets-in-humanmd-every-column-is-here)
- [6.9 table: Identity service, every column of config, idp, subject, scim_token, scim_user, scim_group, scim_membership, proposal, sync_agent and login](#69-table-identity-service-every-column-of-config-idp-subject-scim_token-scim_user-scim_group-scim_membership-proposal-sync_agent-and-login-summarized-in-bullets-in-humanmd-every-column-is-here)
- [6.9 table: Key agent (local SQLite), every column of config, cursor, job and release_policy](#69-table-key-agent-local-sqlite-every-column-of-config-cursor-job-and-release_policy-summarized-in-bullets-in-humanmd-every-column-is-here)
- [6.9 table: Directory sync agent (local SQLite), every column of config, cursor and seen](#69-table-directory-sync-agent-local-sqlite-every-column-of-config-cursor-and-seen-summarized-in-bullets-in-humanmd-every-column-is-here)
- [6.10 table: known gaps F1-F11 in today's engine, with where and shown by](#610-table-known-gaps-f1-f11-in-todays-engine-with-where-and-shown-by-also-in-bullets-in-humanmd-the-where-and-shown-by-columns-are-only-here)
- [6.10 table: the pass rules A1-A7, with scenarios](#610-table-the-pass-rules-a1-a7-with-scenarios-also-in-bullets-in-humanmd-the-scenarios-column-is-only-here)
- [6.10 table: the conflict rules C1-C4, with scenarios](#610-table-the-conflict-rules-c1-c4-with-scenarios-also-in-bullets-in-humanmd-the-scenarios-column-is-only-here)
- [6.10 table: the delete rules D1-D7, with scenarios](#610-table-the-delete-rules-d1-d7-with-scenarios-also-in-bullets-in-humanmd-the-scenarios-column-is-only-here)
- [6.10 table: the names, files and filesystems rules P1-P14, with scenarios](#610-table-the-names-files-and-filesystems-rules-p1-p14-with-scenarios-also-in-bullets-in-humanmd-the-scenarios-column-is-only-here)
- [6.10 table: the failure rules E1-E8, with scenarios](#610-table-the-failure-rules-e1-e8-with-scenarios-also-in-bullets-in-humanmd-the-scenarios-column-is-only-here)
- [6.10 table: the rules for other devices and other people M1-M2, with scenarios](#610-table-the-rules-for-other-devices-and-other-people-m1-m2-with-scenarios-also-in-bullets-in-humanmd-the-scenarios-column-is-only-here)
- [6.10 table: the encryption, packing and compression rules I1-I2, with scenarios](#610-table-the-encryption-packing-and-compression-rules-i1-i2-with-scenarios-also-in-bullets-in-humanmd-the-scenarios-column-is-only-here)
- [6.10 table: the user-visible rule O1, with scenarios](#610-table-the-user-visible-rule-o1-with-scenarios-also-in-bullets-in-humanmd-the-scenarios-column-is-only-here)
- [6.10 table: the security rules S1-S19, with scenarios and the mutants each catches](#610-table-the-security-rules-s1-s19-with-scenarios-and-the-mutants-each-catches-also-in-bullets-in-humanmd-the-scenarios-and-catches-columns-are-only-here)
- [6.10 table: the storage-side rules V1-V7, with scenarios](#610-table-the-storage-side-rules-v1-v7-with-scenarios-also-in-bullets-in-humanmd-the-scenarios-column-is-only-here)
- [6.10 table: the competitors' 15 lessons mapped to rules and example scenarios](#610-table-the-competitors-15-lessons-mapped-to-rules-and-example-scenarios-summarized-in-humanmd-with-three-examples-every-row-is-here)
- [6.10 table: the go-live items and their answers](#610-table-the-go-live-items-and-their-answers-also-in-bullets-in-humanmd)
- [6.11 table: Google Workspace products, their Azlin names and apps](#611-table-google-workspace-products-their-azlin-names-and-apps-also-in-bullets-in-humanmd)
- [6.11 table: platform layer, desktop and phone compared with the browser](#611-table-platform-layer-desktop-and-phone-compared-with-the-browser-also-in-bullets-in-humanmd)
- [7.1 table: the four starting paths, what each asks and never asks](#71-table-the-four-starting-paths-what-each-asks-and-never-asks-also-in-bullets-in-humanmd)
- [7.2 table: admin roles](#72-table-admin-roles-also-in-bullets-in-humanmd)
- [7.2 table: resource roles and their mechanisms](#72-table-resource-roles-and-their-mechanisms-also-in-bullets-in-humanmd)
- [7.3 table: identity providers, sign-in and people and groups](#73-table-identity-providers-sign-in-and-people-and-groups-also-in-bullets-in-humanmd)
- [7.3 table: provisioning, what happens per identity provider event](#73-table-provisioning-what-happens-per-identity-provider-event-also-in-bullets-in-humanmd)
- [7.5 table: a new device for an existing person, the ways and their requirements](#75-table-a-new-device-for-an-existing-person-the-ways-and-their-requirements-also-in-bullets-in-humanmd)
- [7.5 table: a new set of ways back, always made by a device of the person](#75-table-a-new-set-of-ways-back-always-made-by-a-device-of-the-person)
- [7.8 table: secrets, who holds them, when they rotate](#78-table-secrets-who-holds-them-when-they-rotate-also-in-bullets-in-humanmd)
- [7.10 table: who must know and the channel](#710-table-who-must-know-and-the-channel-also-in-bullets-in-humanmd)
- [8.1 table: AzWorkspace, AzCtl and the apps compared (for, sets up, manages, lives in)](#81-table-azworkspace-azctl-and-the-apps-compared-for-sets-up-manages-lives-in-also-in-bullets-in-humanmd)
- [8.3 table: what each Google export holds and where AzWorkspace imports it (step 11)](#83-table-what-each-google-export-holds-and-where-azworkspace-imports-it-step-11-also-in-bullets-in-humanmd-indentation-of-the-list-item-removed)
- [8.4 table: Azlin's names and what runs at each](#84-table-azlins-names-and-what-runs-at-each-also-in-bullets-in-humanmd)
- [8.5 table: the areas AzWorkspace manages, their contents and what each is built on](#85-table-the-areas-azworkspace-manages-their-contents-and-what-each-is-built-on-also-in-bullets-in-humanmd)
- [11.1 table: phase 1 build units S1-S48 (id, unit, main places, depends on)](#111-table-phase-1-build-units-s1-s48-id-unit-main-places-depends-on)
- [11.2 table: phase 2 build units A1-A19 (id, unit, depends on)](#112-table-phase-2-build-units-a1-a19-id-unit-depends-on)
- [11.3 table: phase 3 build units W1-W16 (id, unit, depends on)](#113-table-phase-3-build-units-w1-w16-id-unit-depends-on)
- [12 table: the three places of the load and noisy-neighbour tests (where, what it proves, scale)](#12-table-the-three-places-of-the-load-and-noisy-neighbour-tests-where-what-it-proves-scale)
- [12 table: the noisy neighbours L1-L12 (what each presses on)](#12-table-the-noisy-neighbours-l1-l12-what-each-presses-on)
- [12 table: the privilege-escalation checks E1-E10 (where the server decides, what must hold, how it is tested)](#12-table-the-privilege-escalation-checks-e1-e10-where-the-server-decides-what-must-hold-how-it-is-tested)
- [14 table: the decision register entries referenced by this document (D1-D73)](#14-table-the-decision-register-entries-referenced-by-this-document-d1-d73)

---

### 1.1 table: who runs what: Azlin, the customer and the user's devices per layer (also in bullets in architecture.md)

| | Azlin | The customer | The user's devices |
|---|---|---|---|
| Storage | `storage.azlin.io`: nodes, control plane, the payments service (`pay.azlin.io`), push relay; a static page on `azlin.io`; `drive.azlin.io` on Fly.io, which serves AzDrive for the browser and bridges its packets (6.11) | optionally a self-hosted cluster (with AzCtl); or a white-label front end on its own domain over Azlin's storage (8.7); a relay inside its own network | every key; all encryption and decryption |
| Apps | `meet.azlin.io`, the public meet service; `mail.azlin.io`, AzMail for the browser as static files, a front end only (6.3) | domain, DNS, Cloudflare account, mail ingress and sending relay, meet in org mode, identity service, key agent, directory sync agent | search, transcription, reminders, notifications |
| Never | mail, identity, keys, employee directories, reselling domains | | |

### 1.3 table: glossary: term, meaning, not to be confused with (also in bullets in architecture.md)

| Term | Means | Not to be confused with |
|---|---|---|
| storage node | a server booted from the azinit ISO | |
| seed node | a node DNS lists for first contact | the **node seed**, a node's secret from which its keys derive |
| metadata group | the Raft group that holds `meta.db` (one file: the object index and the registry); one per cluster at first; its voters are picked among the servers the map makes eligible (`meta_eligible`) | |
| map | the signed cluster map: datacenters, servers, disks, rule, voters, roles | |
| epoch | numbered with its subject: map epoch, secret epoch, space key epoch, policy epoch | |
| account | the billing and admin unit; kinds `personal`, `family`, `team`, `business`; today's "drive" | |
| workspace | an account plus its domain and its services | |
| space | the unit of keys, membership, policy and sync: today's encrypted drive, generalized | "drive", which is the account |
| member | a person, or an app principal (`kind = app`), in an account | |
| managed member | a business member whose keys the company can recover through escrow | managed **device**: enrolled in the company's MDM |
| chunk | a content-defined piece of a file, ~1 MiB average | **pack**: the 4 MiB storage object chunks are packed into |
| stripe | the store's coding unit: up to 4 MiB of an object, coded `k + m` into shards; a pack is one stripe | chunk, pack |
| relay | a network forwarder: QUIC packets in over TCP, out over UDP; reads nothing | **AzMail's bridge**: a local service inside AzMail on the desktop that lets Thunderbird, Apple Mail, Outlook or Thunderbird read Azlin mail, calendars and contacts, decrypting locally (IMAP, SMTP, CalDAV, CardDAV on 127.0.0.1) |
| payments | Azlin's service behind `pay.azlin.io` that confirms payments and signs entitlements | the shop, which is the screen in the apps |
| team log | the account's signed, hash-chained log of members, devices, roles, groups, policies and delegations | a space's own membership chain (section 5.9) |
| member assertion | a short-lived statement from the metadata group: "device D is an active member M of account A, groups G" | SSO attestation: from the identity service, "this is subject S" |
| escrow | a company recovery key that can open managed members' keys | |
| key agent | the customer's headless service for automatic approvals and escrow participation | |
| v1 | the first version of formats and protocol (contract 4), complete | **launch**: the first public release (section 11) |

### 1.4 table: engineering rules: number, rule, what it means here (also in bullets in architecture.md)

| # | Rule | What it means here |
|---|---|---|
| 1 | **I/O is a parameter.** Every component takes its network, disk, clock and randomness as an interface. Production passes the real one; tests pass a simulated one driven by a seeded generator, so a failing seed replays exactly. | the disk interface of each disk actor (2.15), noq's socket under turmoil's network, the services' ports (6.2) |
| 2 | **The simulator injects every fault the real world has**: network (loss, delay, reordering, duplicates, partitions), disk (torn and short writes, a flush that lies, writes at the wrong offset, sector errors, flipped bits, slow and vanishing disks), clock (skew, jumps), process (a crash at any point, a restart with or without its disks). | the store's fault layer runs inside the deterministic simulation as well as in the chaos runs, so "nothing acknowledged is lost" (6.10 V1) and "corruption is found and healed" (V5) hold for every seed |
| 3 | **Protocol code is a pure codec**: bytes in, bytes and decisions out, no I/O inside. Every parser has a fuzz target. Every client is tested against our own implementation of the other side. | `azlin/1` framing and headers, the map, the team log, the event derivation (5.13); the client library against the node in the simulator |
| 4 | **Everything has a limit, stated up front**: connections, streams, sessions, `watch` streams, queued events, bytes in flight, buffers, threads, retries, loop iterations. Limits come from the signed `node_config` and are read once at start. At a limit the code refuses (`overloaded`, `retry_after`); no queue, table or thread count grows without bound. | the limits table (2.5); one bounded queue per watcher (5.13); a fixed set of threads per disk (2.15) |
| 5 | **The hot path does not allocate.** Buffers for shards, packets and disk batches are allocated at start, sized from rule 4's limits, and reused. | the shard path in the node and the client's pipeline (2.8); the QUIC library allocates internally, which is accepted |
| 6 | **Nothing on the request path blocks.** No DNS lookup, no control-database call, no `fsync` on a network worker. Host names are resolved at start and then on a fixed interval, whatever the record's TTL. Database calls run in their own tasks; requests read cached copies. | the nodes' control databases and the push relay; disk work runs on each disk's own threads (2.15) |
| 7 | **Work runs at its own pace.** Periodic work runs on fixed ticks; events from outside are queued and handled at the next tick, in batches. A burst outside never becomes a burst inside. | metrics and heartbeats each minute (4.3), the event feed and `watch` delivery per tick (5.13), repair from its queue (2.13) |
| 8 | **Every expensive step is batched.** | one `fdatasync` per disk batch (2.15); one Raft append and one SQLite transaction per batch of requests (2.4); one commit for many files (6.10 E7) |
| 9 | **New credentials are tested before they are used.** A rotated token, a moved database or a new key is tried first (a read, a write of the node's own row, a handshake). Until the test passes the old one stays, and the failure shows in the status line. | `azctl db rotate` and `db move` (4.1), the credential key's rotation (2.4), the preshared-key exchange (3.6) |
| 10 | **Every error has one class**: fatal, retry, retry elsewhere, retry after a delay. The class belongs to the status code, so every client and language binding retries the same way, a bounded number of times, with jittered backoff. | the status table (2.5) |
| 11 | **Invariants are asserted in production.** A broken invariant in the store or the metadata group stops that process rather than writing wrong data: the node goes out and the cluster repairs around it. Assertions are cheap checks, never I/O. Raft apply is the exception to "the node goes out": every voter applies the same entry, so the leader dry-runs each batch before appending it (2.4). | the store's write and read paths, Raft apply, placement |
| 12 | **Recovery time bounds size.** When rebuilding a failed part takes longer than the time between failures, a cluster spirals down. | a server's raw size is capped by a one-week rebuild (2.18); a new voter installs a snapshot in minutes (2.4) |
| 13 | **Estimate, measure, then optimize.** Every design carries a rough number (**est.**); the end round measures it against the raw limit (the disks' sequential rate, UDP with GSO per core, `fdatasync` per batch); an optimization stays only if it beats its baseline (12). Profiles (flame graphs) decide where to look. | D73 |
| 14 | **Few dependencies, every one reviewed.** A new dependency in the node needs a reason a small module of ours cannot meet; every crate passes cargo-vet and `deny.toml`. The scope stays what we use. | no S3 and no HTTP on nodes (D63) |

# R02 tables: every table of lines 159-633, verbatim (for the agents' reference)

### 2.2 table: join code fields
(also in bullets in architecture.md)

  | Field | Purpose |
  |---|---|
  | cluster id, environment | which cluster to ask |
  | anchor | the hash of the cluster's root key, which vouches for each map-key generation (2.19): what a valid map is signed under |
  | join endpoint | the URL of the cluster's `fleet` database and its token: the same token every node uses for `fleet`. Every row in `fleet` is signed by the node that wrote it and checked by its readers, so the token grants no authority (4.1) |
  | one join code | a one-time random code. AzCtl keeps its hash in `ctl` with the profile, datacenter and expiry, and, for a server ordered through a provider's API, the address the provider reported. It matches a join request to the `node.json` it came from |

### 2.4 table: the session plane and the account plane
(also in bullets in architecture.md)

| Session plane: in the metadata group | Account plane: the apps' shop screen and the payments service |
|---|---|
| refresh: a signature of the device key -> a short-lived credential | signup, checkout, payment webhooks, refunds |
| devices, revocations | blind period-token issuance (D37) |
| map, seeds, node list, **prices** (`price_list` verb, the signed price ladder from `ctl`) | cash-by-post codes, tax, capacity gate |
| lockdown, revocation, devices, recovery requests | entitlements, signed with the payments key and submitted through the protocol |
| member assertions, link and request resolution | |

### 2.4 table: signup policy
(also in bullets in architecture.md)

  | Policy | Who can create an account | Who signs the entitlement |
  |---|---|---|
  | `paid` | anyone holding the connection string, by paying | the payments service |
  | `free` | anyone holding the connection string; every plan costs zero | the metadata group, only for the free plans the operator signed into the price list |
  | `invite` | only holders of an invite: made in AzCtl, or by a workspace admin within the quota the operator gave that workspace | AzCtl, with the payments key from the Keychain |

# R03 tables (verbatim from the snapshot, lines 634-1060)

### 2.5 table: the verbs, by range (also in bullets in architecture.md)

| Range | Verbs |
|---|---|
| 0x00 session | `hello`, `ping`, `map_get`, `price_list`, `session_refresh`, `watch`, `device_enroll_begin`, `device_remove`, `member_assert`, `push_register`, `node_order`, `restore_get` |
| 0x01 data | `pack_put` (mode b), `shard_put` (modes a and c), `shard_forward` (mode c), `pack_commit`, `object_get` (ranged), `object_locate` (direct shard reads), `object_delete`, `pack_cancel` (D30), `object_list`, `object_restore` |
| 0x02 space | `head_get`, `head_set`, `head_list`, `restore_as_of`, `space_key_get`, `space_create`, `space_key_rotate`, `log_append`, `log_get`, `retention_set`, `space_chain_get`, `space_history_set`, `keys_add`, `space_list` |
| 0x03 sharing | `link_create`, `link_update`, `link_revoke`, `link_list`, `link_resolve`, `link_login`, `grant_set`, `grant_revoke`, `request_create`, `request_upload`, `request_revoke`, `inbox_list` |
| 0x04 team | `team_log_append`, `team_log_get`, `entitlement_put`, `member_get` |
| 0x05 durability | `object_verify`, `lock_set`, `lock_get`, `hold_set` |
| 0x06 | reserved |
| 0x07 region | `replicate_stream`, `replica_status`, `space_promote` |

### 2.5 table: the right of every message (the rights are explained in architecture.md)

| Message | Right | Besides |
|---|---|---|
| `hello` | `Anybody` | - |
| `ping` | `Anybody` | the signed time only for a known caller; the state of the server only for the operator |
| `map_get` | `Anybody` | the full map for devices and apps of an account and for the operator; strangers and links get the seeds (2.3) |
| `price_list` | `Anybody` | - |
| `session_refresh` | `Anybody` | the proof is in the body; a way back signs in here too (7.5) |
| `watch` | `Own` | and `Read` for each space that it names, asked again before each piece of news |
| `device_enroll_begin` | `Anybody` | only with the word of the company's sign-in or of a device of the account |
| `device_remove` | `Signed` | - |
| `member_assert` | `Own` | - |
| `push_register` | `Own` | - |
| `node_order` | `Service` | anybody with an order that the operator signed; its file is read only after the signature was checked |
| `restore_get` | `Anybody` | the row of the own team log only for a member of that account; the row of another account: `Read` in a space whose list of members names it |
| `pack_put` | `Change` | - |
| `shard_put` | `OwnUpload` | - |
| `shard_forward` | `OwnUpload` | - |
| `pack_commit` | `Change` | and `OwnUpload` for the upload that it names |
| `object_get` | `Open` | a file of a request: `Change`, as for `inbox_list` |
| `object_locate` | `Read` | never a link; a file of a request: `Change` |
| `object_delete` | `Change` | with a signed record (5.8) |
| `pack_cancel` | `OwnUpload` | - |
| `object_list` | `Read` | never a link; the files of requests: `Change` |
| `object_restore` | `Change` | with a signed record (5.8) |
| `head_get` | `Read` | never a link |
| `head_set` | `Change` | - |
| `head_list` | `Read` | - |
| `restore_as_of` | `Service` | anybody with a record that the operator signed |
| `space_key_get` | `Own` | only what is sealed to this person, their groups and this device; an app gets the keys of its spaces; the proof of the key of a file request only who may send files to it |
| `space_create` | `Signed` | - |
| `space_key_rotate` | `Signed` | - |
| `log_append` | `Append` | tidying up a log: `Change` |
| `log_get` | `Read` | a link reads its own comment log with `Append`; the log of orders: `Manage`, and the admins of the account |
| `retention_set` | `Signed` | - |
| `space_chain_get` | `Read` | and owners and admins of the account |
| `space_history_set` | `Signed` | - |
| `keys_add` | `Own` | each wrap for itself, and only of a key that the sender may have too; a wrap is called damaged only by the one to whom it is sealed |
| `space_list` | `Own` | only the spaces in which this person or this app has a role now; the list of those without a manager: `Member`, and only owners and admins of the account |
| `link_create` | `Read` | and the account's rule about who may make links (5.10); never a guest of another account |
| `link_update` | `Manage` | or whoever made the link; a newer version of the same file also with `Change` |
| `link_revoke` | `Own` | then `Manage` for each link by itself, or whoever made it |
| `link_list` | `Read` | `Own` when it asks for all links, and then each link is looked up by itself; a manager sees all, everybody else their own |
| `link_resolve` | `Anybody` | - |
| `link_login` | `Anybody` | - |
| `grant_set` | `Signed` | - |
| `grant_revoke` | `Signed` | - |
| `request_create` | `Signed` | - |
| `request_upload` | `Drop` | - |
| `request_revoke` | `Signed` | - |
| `inbox_list` | `Change` | `Own` when it asks for all requests, and then the space of each request is looked up by itself |
| `team_log_append` | `Signed` | `Joining` for the first entry of an account and for whoever accepts an invitation, `Recovering` for a way back |
| `team_log_get` | `Member` | or `Recovering` |
| `entitlement_put` | `Service` | anybody with a paper that the payments service signed, at most 24 KiB |
| `member_get` | `Member` | with a space `Read`: a guest of a space that this account owns, about people of that space |
| `object_verify` | `Read` | - |
| `lock_set` | `Signed` | - |
| `lock_get` | `Read` | - |
| `hold_set` | `Signed` | - |
| `replicate_stream` | `OtherNode` | - |
| `replica_status` | `Read` | - |
| `space_promote` | `Signed` | by an admin of the account with a passkey, or by the operator |

### 2.5 table: the status codes, their class and what the client does (also in bullets in architecture.md)

| Status | Class | The client |
|---|---|---|
| `ok` | - | - |
| `conflict` | retry | re-reads the head, merges, tries again (a CAS lost to another device) |
| `map_stale` | retry | fetches the newer map epoch the answer names, then repeats |
| `overloaded` | elsewhere | uses one of the alternatives the answer lists |
| `lagging` | elsewhere | a replica has not applied the row yet: asks the leader (2.4) |
| `retry_after` | after | waits the delay the answer gives |
| `not_ready` | after | the cluster takes no account data yet: its off-site copy is not set up or has failed for a day (2.17); shows "Storage is being set up" |
| `not_found`, `forbidden`, `unsupported_verb` | fatal | shows it |
| `bad_request`, `not_sealed` | fatal | a bug: reported as one |
| `revoked` | fatal | stops and signs in again |
| `quota_exceeded`, `locked` | fatal | shows the plan or the lock |
| `client_too_old` | fatal | asks for the update |

### 2.5 table: the limits, their defaults and what happens at the limit (also in bullets in architecture.md)

| Limit | Default **est.** | At the limit |
|---|---|---|
| connections per node | 100,000 | new handshakes get Retry, then `overloaded` (3.5) |
| connections per device | 8 | `overloaded` for the extra one |
| open streams per connection | 256 | no new stream credit (QUIC flow control) |
| bytes in flight per connection | the path's bandwidth-delay product, at most 64 MiB | flow control |
| open upload sessions per device | 64 | `retry_after` |
| request header | 16 KiB | `bad_request` |
| `log_append` record | 64 KiB | `bad_request` |
| uncompacted append-log bytes per account (they count against its quota) | 2 GiB | `quota_exceeded`; the account's devices get a notice to compact (5.13) |
| `watch` streams per node | 50,000 | `overloaded`; the device goes to its backup home node (5.13) |
| spaces in one `watch` subscription | 20,000 | `bad_request` |
| queued events per watcher | one per (space, kind) | coalesced; security kinds are never dropped (5.13) |

What the metadata group counts for each person of an account:

| What | Default **est.** | At the limit |
|---|---|---|
| bytes in the logs | no more than is free afterwards, so 1 GiB for a person who is alone | `quota_exceeded`, and the answer says that it is his share |
| new heads | 10,000 at once, then one every 30 seconds | `retry_after` |
| spaces that somebody makes, archived ones too | 10,000 for a person, 100,000 for all people of the account | `quota_exceeded`, and the answer says which of the two it is |

### 2.5 table: the fields of every header and body

A header is a CBOR map with the numbers here as keys. `(1 A / 2 B: x ..)` is one of several cases, written as an array of its number and its parts;
without parts anywhere it is the number alone. `{..}` is a map inside, `0 to 8 times [..]` a list. `libs/wire` has the types, and its test
`the_table_of_the_plan_has_the_fields_of_the_code` compares this table with them.

| Document | Where | Fields | Most bytes |
|---|---|---|---|
| BadRequest | `bad_request` refusal | 1 why: (1 TooLong / 2 CutOff / 3 MoreBytes / 4 Spelling / 5 UnknownKey / 6 Missing / 7 OtherKind / 8 OverLimit / 9 UnknownWord / 10 NotAllowed / 11 Flags / 12 Body / 13 Order / 14 Wrap: epoch 1 to 4294967295, why (1 Suite / 2 Recipient / 3 Context / 4 Signer / 5 Signature)) | 10 |
| ClientTooOld | `client_too_old` refusal | 1 smallest: [0 to 65535, 0 to 65535, 0 to 65535] | 12 |
| Conflict | `conflict` refusal | 1 with: (1 Head: head (1 Never: restores number / 2 At: number number from 1, hash 48 bytes, restores number) / 2 NoObject / 3 KeyEpoch: epoch 1 to 4294967295 / 4 Entry: seq number, hash 48 bytes / 5 Restore: newest number / 6 OtherBytes: hash 32 bytes / 7 Right: places {1 team: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}; 2 space: (1 Unset / 2 Is: value {1 seq: number; 2 hash: 48 bytes; 3 restores: number})} / 8 Link: changed number from 1 / 9 Ends / 10 NoWrap: of (1 Member: member 16 bytes / 2 Group: group 16 bytes / 3 Space: space 16 bytes / 4 Names), place {1 epoch: 1 to 4294967295; 2 kind: (1 MemberKey / 2 GroupKey / 3 SpaceKey / 4 Escrow / 5 Older / 6 Names / 7 Recovery); 3 recipient: 32 bytes}) | 153 |
| Deletions | `object_delete` body | 1 outcomes: 1 to 1000 times [(1 Gone / 2 NotThere / 3 Locked: held (1 Until: time 0 to 253402300799 / 2 LegalHold) / 4 NotKnown: why (1 Refused / 2 TooLong / 3 Unreadable / 4 Failed / 5 NoAnswer) / 5 Changed: hash 32 bytes / 6 StillNeeded: by (1 Head / 2 Link / 3 Record) / 7 TooFresh: until 0 to 253402300799)] | 36005 |
| DeviceEnrollBegin | `device_enroll_begin` question | 1 account: 16 bytes; 2 member: 16 bytes; 3 device: 16 bytes | 55 |
| DeviceEnrollBeginAnswer | `device_enroll_begin` answer | 1 state: (1 Waits / 2 Held: until 0 to 253402300799 / 3 Approved / 4 TooMany / 5 OthersWait / 6 OtherKeys) | 13 |
| DeviceRemove | `device_remove` question | none | 1 |
| DropReceipts | `request_upload` body | 1 receipts: 0 to 32 times [{1 text: {1 node: 48 bytes; 2 space: 16 bytes; 3 name: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 4 hash: 32 bytes; 5 parts: 1 to 32 times [0 to 31]; 6 map: {1 number: number from 1; 2 hash: 48 bytes}; 7 time: 0 to 253402300799}; 2 signatures: 1 to 7168 bytes; 3 public: 1 to 4096 bytes}] | 373892 |
| Enrollment | `device_enroll_begin` body | 1 keys: 1 to 8192 bytes; 2 chip: (1 Unset / 2 Is: value (1 P256: chip (1 SecureEnclave / 2 Tpm / 3 StrongBox), public 65 bytes)); 3 label: (1 Unset / 2 Is: value 1 to 4096 bytes); 4 way: (1 OwnDevice / 2 Admins / 3 Escrow); 5 evidence: 1 to 8 times [{1 kind: (1 Phrase / 2 Admins / 3 SignOn / 4 Escrow / 5 Device); 2 bytes: 1 to 24576 bytes}] | 209040 |
| EntitlementPut | `entitlement_put` question | none | 1 |
| EntitlementPutAnswer | `entitlement_put` answer | 1 outcome: (1 Now: number number from 1 / 2 Already / 3 Older: newest number from 1 / 4 AnotherWithThisNumber / 5 Never: why (1 Erased / 2 SmallerKind / 3 Over)) | 13 |
| EntryAdded | `device_remove` answer, `grant_revoke` answer, `grant_set` answer, `request_create` answer, `request_revoke` answer, `retention_set` answer, `space_create` answer, `space_history_set` answer, `space_key_rotate` answer, `team_log_append` answer | 1 seq: number; 2 hash: 48 bytes; 3 time: 0 to 253402300799; 4 again: (1 Now / 2 Already) | 74 |
| Forbidden | `forbidden` refusal | 1 why: (1 Stranger / 2 Role / 3 Operator / 4 Refresh / 5 NotProven / 6 Expired / 7 Unpaid / 8 ReadOnly / 9 Ended: how (1 ByEntry: place {1 seq: number; 2 hash: 48 bytes; 3 restores: number} / 2 OnDay: time 0 to 253402300799) / 10 Quorum / 11 EntrySignature / 12 Policy / 13 Plan / 14 NoPerson / 15 NotYet / 16 NewAccount: why (1 NobodyPaid / 2 InvitationUnknown / 3 InvitationUsed / 4 InvitationOver / 5 SofterRules: kind (1 Personal / 2 Family / 3 Team / 4 Business)) / 17 NewerThanThis: most [0 to 65535, 0 to 65535, 0 to 65535]) | 78 |
| GrantRevoke | `grant_revoke` question | 1 space: 16 bytes | 19 |
| GrantSet | `grant_set` question | 1 space: 16 bytes | 19 |
| GuestPlaces | `log_get` body | 1 places: 1 to 1024 times [{1 account: 16 bytes; 2 place: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}}] | 94213 |
| HeadGet | `head_get` question | 1 space: 16 bytes; 2 newest: (1 Never / 2 Head: number number from 1) | 31 |
| HeadGetAnswer | `head_get` answer | 1 head: (1 Never: restores number / 2 At: number number from 1, hash 48 bytes, restores number); 2 seen: (1 Leader / 2 MaybeOld); 3 signed: (1 Unset / 2 Is: value {1 account: 16 bytes; 2 space: 16 bytes; 3 place: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}; 4 times: 48 bytes; 5 log: (1 Never: restores number / 2 At: entry {1 number: number from 1; 2 hash: 48 bytes}, restores number); 6 signed: 0 to 253402300799; 7 signer: 48 bytes; 8 signatures: 1 to 7168 bytes}) | 7545 |
| HeadList | `head_list` question | 1 space: 16 bytes; 2 from: number from 1; 3 most: 1 to 256 | 33 |
| HeadListAnswer | `head_list` answer | 1 kept: (1 Never / 2 From: oldest number from 1, newest number from 1); 2 rest: (1 End / 2 More) | 24 |
| HeadSet | `head_set` question | 1 space: 16 bytes; 2 expected: (1 Never / 2 Head: number number from 1, hash 48 bytes); 3 key_epoch: 1 to 4294967295 | 87 |
| HeadSetAnswer | `head_set` answer | 1 again: (1 Now / 2 Already); 2 number: number from 1; 3 hash: 48 bytes; 4 time: 0 to 253402300799; 5 pieces: (1 Home: may_lose (1 NoServer / 2 OneServer / 3 TwoServers / 4 ThreeServers) / 2 NotHome: may_lose (1 NoServer / 2 OneServer / 3 TwoServers / 4 ThreeServers)) | 78 |
| Heads | `head_list` body | 1 heads: 0 to 256 times [{1 number: number from 1; 2 time: 0 to 253402300799; 3 writer: (1 Device: device 16 bytes / 2 Operator); 4 restores: number; 5 locked: (1 Unset / 2 Is: value 0 to 253402300799); 6 restored: (1 Unset / 2 Is: value number from 1); 7 value: 1 to 4096 bytes}] | 1068805 |
| Healths | `object_verify` body | 1 outcomes: 1 to 1000 times [(1 Whole: read (1 Unset / 2 Is: value 0 to 253402300799), pieces (1 Home: may_lose (1 NoServer / 2 OneServer / 3 TwoServers / 4 ThreeServers) / 2 NotHome: may_lose (1 NoServer / 2 OneServer / 3 TwoServers / 4 ThreeServers)) / 2 Short: missing 0 to 32, spare 0 to 32, read (1 Unset / 2 Is: value 0 to 253402300799) / 3 Lost / 4 NotThere / 5 NotKnown: why (1 Refused / 2 TooLong / 3 Unreadable / 4 Failed / 5 NoAnswer))] | 17005 |
| Hello | `hello` question | 1 client: [0 to 65535, 0 to 65535, 0 to 65535]; 2 platform: (1 Mac / 2 Windows / 3 Linux / 4 Ios / 5 Android / 6 Web / 7 Server); 3 features: 0 to 32 times [text of 1 to 64 bytes]; 4 map: (1 Never / 2 Map: map {1 number: number from 1; 2 hash: 48 bytes}); 5 caller: (1 Stranger / 2 Known) | 2196 |
| HelloAnswer | `hello` answer | 1 features: 0 to 32 times [text of 1 to 64 bytes]; 2 limits: {1 connections_per_node: number; 2 connections_per_device: number; 3 open_streams_per_connection: number; 4 bytes_in_flight_per_connection: number; 5 open_upload_sessions_per_device: number; 6 request_header: number; 7 log_append_record: number; 8 uncompacted_log_bytes_per_account: number; 9 watch_streams_per_node: number; 10 spaces_per_watch: number}; 3 map: {1 number: number from 1; 2 hash: 48 bytes}; 4 load: (1 Free / 2 Busy / 3 Full); 5 smallest: [0 to 65535, 0 to 65535, 0 to 65535]; 6 stand: (1 Unset / 2 Is: value {1 seq: number; 2 hash: 48 bytes; 3 restores: number}) | 2369 |
| HelloBody | `hello` body | 1 credential: 1 to 24576 bytes; 2 proof: (1 None / 2 Key: public 1 to 4096 bytes, signatures 1 to 7168 bytes / 3 KeyAndHardware: public 1 to 4096 bytes, signatures 1 to 7168 bytes, hardware (1 P256: signature 64 bytes)) | 35922 |
| HoldSet | `hold_set` question | 1 space: 16 bytes | 19 |
| HoldSetAnswer | `hold_set` answer | 1 again: (1 Now / 2 Already) | 3 |
| Inbox | `inbox_list` body | 1 files: 0 to 256 times [{1 request: 16 bytes; 2 drop: 16 bytes; 3 space: 16 bytes; 4 length: 1 to 4259840; 5 hash: 32 bytes; 6 time: 0 to 253402300799; 7 sender: (1 Unset / 2 Is: value 1 to 7168 bytes); 8 first: (1 Unset / 2 Is: value 16 bytes)}] | 1868805 |
| InboxList | `inbox_list` question | 1 of: (1 Everything / 2 Space: space 16 bytes / 3 Request: request 16 bytes); 2 after: (1 Start / 2 Drop: request 16 bytes, drop 16 bytes); 3 most: 1 to 256 | 62 |
| InboxListAnswer | `inbox_list` answer | 1 rest: (1 End / 2 More) | 3 |
| KeysAdd | `keys_add` question | none | 1 |
| KeysAddAnswer | `keys_add` answer | none | 1 |
| Lagging | `lagging` refusal | 1 leader: (1 Node: node 48 bytes / 2 Electing) | 54 |
| Link | `link_list` body | 1 link: 0 to 1152921504606846975; 2 space: 16 bytes; 3 by: 16 bytes; 4 made: 0 to 253402300799; 5 kind: (1 File / 2 Selection / 3 FolderSnapshot / 4 FolderLive / 5 Version); 6 manifest: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 7 options: {1 audience: (1 Anyone / 2 SignedIn / 3 Members / 4 Groups: groups 1 to 100 times [16 bytes] / 5 People: people 1 to 100 times [16 bytes] / 6 Approval); 2 app_only: (1 Off / 2 On); 3 subfolders: (1 Off / 2 On); 4 not_before: (1 Unset / 2 Is: value 0 to 253402300799); 5 expires: (1 Unset / 2 Is: value 0 to 253402300799); 6 expires_after_open: (1 Unset / 2 Is: value 1 to 315360000); 7 idle_expiry: (1 Unset / 2 Is: value 1 to 315360000); 8 one_time: (1 Off / 2 On); 9 most_downloads: (1 Unset / 2 Is: value 1 to 4294967295); 10 most_bytes: (1 Unset / 2 Is: value number from 1); 11 most_devices: (1 Unset / 2 Is: value 1 to 65535); 12 rights: (1 Download / 2 PreviewOnly); 13 upload: (1 Off / 2 On); 14 edit: (1 Off / 2 On); 15 comment: (1 Off / 2 On); 16 reshare: (1 Off / 2 On); 17 watermark: (1 Off / 2 On); 18 notify: (1 Never / 2 FirstOpen / 3 EveryOpen); 19 open_log: (1 Off / 2 On); 20 title: (1 Unset / 2 Is: value 1 to 512 bytes); 21 message: (1 Unset / 2 Is: value 1 to 4096 bytes); 22 slug: (1 Unset / 2 Is: value text of 3 to 64 bytes)}; 8 password: (1 Off / 2 On); 9 state: (1 Open / 2 Paused: by 1 to 4 times [(1 Owner / 2 Reports / 3 Operator / 4 Lock)] / 3 Ended: time 0 to 253402300799); 10 used: {1 downloads: number; 2 bytes: number; 3 devices: number; 4 first_open: (1 Unset / 2 Is: value 0 to 253402300799); 5 last_open: (1 Unset / 2 Is: value 0 to 253402300799)}; 11 request: (1 Unset / 2 Is: value {1 id: 16 bytes; 2 key: 1 to 4096 bytes}); 12 comments: (1 Unset / 2 Is: value 16 bytes); 13 changed: number from 1; 14 own: (1 Unset / 2 Is: value 1 to 1024 bytes) | 11960 |
| LinkChanges | `link_update` body | 1 changes: 1 to 32 times [(1 AppOnly: to (1 Off / 2 On) / 2 NotBefore: to (1 Unset / 2 Is: value 0 to 253402300799) / 3 Expires: to (1 Unset / 2 Is: value 0 to 253402300799) / 4 ExpiresAfterOpen: to (1 Unset / 2 Is: value 1 to 315360000) / 5 IdleExpiry: to (1 Unset / 2 Is: value 1 to 315360000) / 6 OneTime: to (1 Off / 2 On) / 7 MostDownloads: to (1 Unset / 2 Is: value 1 to 4294967295) / 8 MostBytes: to (1 Unset / 2 Is: value number from 1) / 9 MostDevices: to (1 Unset / 2 Is: value 1 to 65535) / 10 Rights: to (1 Download / 2 PreviewOnly) / 11 Upload: to (1 Off / 2 On) / 12 Edit: to (1 Off / 2 On) / 13 Comment: to (1 Off / 2 On) / 14 Reshare: to (1 Off / 2 On) / 15 Watermark: to (1 Off / 2 On) / 16 Notify: to (1 Never / 2 FirstOpen / 3 EveryOpen) / 17 OpenLog: to (1 Off / 2 On) / 18 Title: to (1 Unset / 2 Is: value 1 to 512 bytes) / 19 Message: to (1 Unset / 2 Is: value 1 to 4096 bytes) / 20 Slug: to (1 Unset / 2 Is: value text of 3 to 64 bytes) / 21 Request: to {1 id: 16 bytes; 2 key: 1 to 4096 bytes} / 22 Comments: to 16 bytes / 23 Person: wrap {1 member: 16 bytes; 2 key: 32 bytes; 3 envelope: 1 to 10240 bytes})] | 329604 |
| LinkCreate | `link_create` question | 1 link: 0 to 1152921504606846975; 2 space: 16 bytes; 3 kind: (1 File / 2 Selection / 3 FolderSnapshot / 4 FolderLive / 5 Version); 4 manifest: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 5 options: {1 audience: (1 Anyone / 2 SignedIn / 3 Members / 4 Groups: groups 1 to 100 times [16 bytes] / 5 People: people 1 to 100 times [16 bytes] / 6 Approval); 2 app_only: (1 Off / 2 On); 3 subfolders: (1 Off / 2 On); 4 not_before: (1 Unset / 2 Is: value 0 to 253402300799); 5 expires: (1 Unset / 2 Is: value 0 to 253402300799); 6 expires_after_open: (1 Unset / 2 Is: value 1 to 315360000); 7 idle_expiry: (1 Unset / 2 Is: value 1 to 315360000); 8 one_time: (1 Off / 2 On); 9 most_downloads: (1 Unset / 2 Is: value 1 to 4294967295); 10 most_bytes: (1 Unset / 2 Is: value number from 1); 11 most_devices: (1 Unset / 2 Is: value 1 to 65535); 12 rights: (1 Download / 2 PreviewOnly); 13 upload: (1 Off / 2 On); 14 edit: (1 Off / 2 On); 15 comment: (1 Off / 2 On); 16 reshare: (1 Off / 2 On); 17 watermark: (1 Off / 2 On); 18 notify: (1 Never / 2 FirstOpen / 3 EveryOpen); 19 open_log: (1 Off / 2 On); 20 title: (1 Unset / 2 Is: value 1 to 512 bytes); 21 message: (1 Unset / 2 Is: value 1 to 4096 bytes); 22 slug: (1 Unset / 2 Is: value text of 3 to 64 bytes)}; 6 request: (1 Unset / 2 Is: value {1 id: 16 bytes; 2 key: 1 to 4096 bytes}); 7 comments: (1 Unset / 2 Is: value 16 bytes) | 10822 |
| LinkCreateAnswer | `link_create` answer | 1 outcome: (1 Now: again (1 Now / 2 Already), time 0 to 253402300799, forced 0 to 24 times [(1 Audience / 2 Password / 3 AppOnly / 4 Kind / 5 Subfolders / 6 NotBefore / 7 Expires / 8 ExpiresAfterOpen / 9 IdleExpiry / 10 OneTime / 11 MostDownloads / 12 MostBytes / 13 MostDevices / 14 Rights / 15 Upload / 16 Edit / 17 Comment / 18 Reshare / 19 Watermark / 20 Notify / 21 OpenLog / 22 Title / 23 Message / 24 Slug)], changed number from 1 / 2 SlugTaken / 3 PolicyForbids: options 1 to 24 times [(1 Audience / 2 Password / 3 AppOnly / 4 Kind / 5 Subfolders / 6 NotBefore / 7 Expires / 8 ExpiresAfterOpen / 9 IdleExpiry / 10 OneTime / 11 MostDownloads / 12 MostBytes / 13 MostDevices / 14 Rights / 15 Upload / 16 Edit / 17 Comment / 18 Reshare / 19 Watermark / 20 Notify / 21 OpenLog / 22 Title / 23 Message / 24 Slug)] / 4 Contradicts: options 1 to 24 times [(1 Audience / 2 Password / 3 AppOnly / 4 Kind / 5 Subfolders / 6 NotBefore / 7 Expires / 8 ExpiresAfterOpen / 9 IdleExpiry / 10 OneTime / 11 MostDownloads / 12 MostBytes / 13 MostDevices / 14 Rights / 15 Upload / 16 Edit / 17 Comment / 18 Reshare / 19 Watermark / 20 Notify / 21 OpenLog / 22 Title / 23 Message / 24 Slug)] / 5 IdTaken) | 73 |
| LinkFace | `link_resolve` body | 1 kind: (1 File / 2 Selection / 3 FolderSnapshot / 4 FolderLive / 5 Version); 2 title: (1 Unset / 2 Is: value 1 to 512 bytes); 3 message: (1 Unset / 2 Is: value 1 to 4096 bytes); 4 password: (1 Off / 2 On); 5 app_only: (1 Off / 2 On); 6 open_log: (1 Off / 2 On) | 4629 |
| LinkGrants | `link_update` body | 1 grants: 0 to 16384 times [{1 object: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 2 part: (1 Whole / 2 Bytes: from 0 to 4259840, count 1 to 4259840)}] | 2932741 |
| LinkList | `link_list` question | 1 of: (1 Everything / 2 Space: space 16 bytes / 3 One: link 0 to 1152921504606846975); 2 after: (1 Start / 2 Link: link 0 to 1152921504606846975); 3 most: 1 to 1000 | 37 |
| LinkListAnswer | `link_list` answer | 1 rows: 0 to 1000; 2 rest: (1 End / 2 More) | 7 |
| LinkLogin | `link_login` question | 1 asked: (1 Id: link 0 to 1152921504606846975 / 2 Slug: slug text of 3 to 64 bytes); 2 step: (1 First / 2 Second: login 16 bytes) | 90 |
| LinkLoginAnswer | `link_login` answer | 1 outcome: (1 GoOn: login 16 bytes / 2 Right / 3 Wrong: left 0 to 100 / 4 TooMany: whose (1 Yours / 2 Everybodys), until 0 to 253402300799 / 5 NoPassword) | 21 |
| LinkParts | `link_create` body | 1 grants: 0 to 16384 times [{1 object: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 2 part: (1 Whole / 2 Bytes: from 0 to 4259840, count 1 to 4259840)}]; 2 password: (1 Unset / 2 Is: value 1 to 1024 bytes); 3 wraps: 0 to 1000 times [{1 member: 16 bytes; 2 key: 32 bytes; 3 envelope: 1 to 10240 bytes}]; 4 own: 1 to 1024 bytes | 13232803 |
| LinkResolve | `link_resolve` question | 1 asked: (1 Id: link 0 to 1152921504606846975 / 2 Slug: slug text of 3 to 64 bytes); 2 step: (1 Look / 2 Open / 3 OpenAndBeNamed / 4 GoOn); 3 device: (1 Unset / 2 Is: value 16 bytes) | 92 |
| LinkResolveAnswer | `link_resolve` answer | 1 outcome: (1 Open / 2 Face / 3 SignIn / 4 NotForYou / 5 AskFirst: request (1 Unset / 2 Is: value {1 id: 16 bytes; 2 key: 1 to 4096 bytes}) / 6 Password / 7 WillBeNamed / 8 Ended / 9 Used / 10 Blocked / 11 Paused / 12 NoPublicLinks / 13 NotYet: opens 0 to 253402300799 / 14 Expired: by (1 Date / 2 AfterOpen / 3 Idle) / 15 NoDownloadsLeft / 16 NoBytesLeft / 17 WhichDevice / 18 TooManyDevices / 19 EnoughForToday: wait 1 to 315360000 / 20 OldCredential) | 4125 |
| LinkRevoke | `link_revoke` question | 1 links: 1 to 1000 times [0 to 1152921504606846975] | 9005 |
| LinkRevokeAnswer | `link_revoke` answer | 1 outcomes: 1 to 1000 times [(1 Now / 2 Already / 3 NotThere / 4 NotAllowed)] | 1005 |
| LinkUpdate | `link_update` question | 1 link: 0 to 1152921504606846975; 2 seen: number from 1; 3 change: (1 Options / 2 Audience: to (1 Anyone / 2 SignedIn / 3 Members / 4 Groups: groups 1 to 100 times [16 bytes] / 5 People: people 1 to 100 times [16 bytes] / 6 Approval) / 3 Repoint: manifest (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes) / 4 Rotate: to 0 to 1152921504606846975, kind (1 File / 2 Selection / 3 FolderSnapshot / 4 FolderLive / 5 Version), subfolders (1 Off / 2 On), audience (1 Anyone / 2 SignedIn / 3 Members / 4 Groups: groups 1 to 100 times [16 bytes] / 5 People: people 1 to 100 times [16 bytes] / 6 Approval), manifest (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes), request (1 Unset / 2 Is: value {1 id: 16 bytes; 2 key: 1 to 4096 bytes}), title (1 Unset / 2 Is: value 1 to 512 bytes), message (1 Unset / 2 Is: value 1 to 4096 bytes) / 5 Pause / 6 Resume) | 10642 |
| LinkUpdateAnswer | `link_update` answer | 1 outcome: (1 Now: again (1 Now / 2 Already), forced 0 to 24 times [(1 Audience / 2 Password / 3 AppOnly / 4 Kind / 5 Subfolders / 6 NotBefore / 7 Expires / 8 ExpiresAfterOpen / 9 IdleExpiry / 10 OneTime / 11 MostDownloads / 12 MostBytes / 13 MostDevices / 14 Rights / 15 Upload / 16 Edit / 17 Comment / 18 Reshare / 19 Watermark / 20 Notify / 21 OpenLog / 22 Title / 23 Message / 24 Slug)], changed number from 1 / 2 Rotated: again (1 Now / 2 Already), changed number from 1 / 3 NeedsNewKey: options 1 to 24 times [(1 Audience / 2 Password / 3 AppOnly / 4 Kind / 5 Subfolders / 6 NotBefore / 7 Expires / 8 ExpiresAfterOpen / 9 IdleExpiry / 10 OneTime / 11 MostDownloads / 12 MostBytes / 13 MostDevices / 14 Rights / 15 Upload / 16 Edit / 17 Comment / 18 Reshare / 19 Watermark / 20 Notify / 21 OpenLog / 22 Title / 23 Message / 24 Slug)] / 4 Frozen: by (1 Owner / 2 Reports / 3 Operator / 4 Lock) / 5 Over / 6 SlugTaken / 7 PolicyForbids: options 1 to 24 times [(1 Audience / 2 Password / 3 AppOnly / 4 Kind / 5 Subfolders / 6 NotBefore / 7 Expires / 8 ExpiresAfterOpen / 9 IdleExpiry / 10 OneTime / 11 MostDownloads / 12 MostBytes / 13 MostDevices / 14 Rights / 15 Upload / 16 Edit / 17 Comment / 18 Reshare / 19 Watermark / 20 Notify / 21 OpenLog / 22 Title / 23 Message / 24 Slug)] / 8 Contradicts: options 1 to 24 times [(1 Audience / 2 Password / 3 AppOnly / 4 Kind / 5 Subfolders / 6 NotBefore / 7 Expires / 8 ExpiresAfterOpen / 9 IdleExpiry / 10 OneTime / 11 MostDownloads / 12 MostBytes / 13 MostDevices / 14 Rights / 15 Upload / 16 Edit / 17 Comment / 18 Reshare / 19 Watermark / 20 Notify / 21 OpenLog / 22 Title / 23 Message / 24 Slug)] / 9 NotLive / 10 HasOne / 11 IdTaken) | 64 |
| LockGet | `lock_get` question | 1 space: 16 bytes; 2 of: (1 Space / 2 Object: name (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes)) | 186 |
| LockGetAnswer | `lock_get` answer | 1 lock: (1 Known: value {1 rule: (1 None / 2 Governance: days 1 to 36500 / 3 Compliance: days 1 to 36500); 2 until: (1 Unset / 2 Is: value 0 to 253402300799); 3 hold: (1 Unset / 2 Is: value 0 to 253402300799)} / 2 NotThere / 3 NotKnown: why (1 Refused / 2 TooLong / 3 Unreadable / 4 Failed / 5 NoAnswer) / 4 SignedByAnother) | 35 |
| LockSet | `lock_set` question | 1 space: 16 bytes | 19 |
| LockSetAnswer | `lock_set` answer | 1 again: (1 Now / 2 Already) | 3 |
| Locked | `locked` refusal | 1 held: (1 Until: time 0 to 253402300799 / 2 LegalHold) | 13 |
| LogAppend | `log_append` question | 1 space: 16 bytes; 2 log: 16 bytes; 3 kind: (1 Message / 2 TidyUp) | 39 |
| LogAppendAnswer | `log_append` answer | 1 number: number from 1; 2 time: 0 to 253402300799; 3 running: 48 bytes; 4 again: (1 Now / 2 Already) | 74 |
| LogGet | `log_get` question | 1 space: 16 bytes; 2 what: (1 Records: of (1 Named: log 16 bytes / 2 Comments: log 16 bytes / 3 Orders), from number from 1, most 1 to 256 / 2 Ends / 3 SignedEnds: key_epoch 1 to 4294967295 / 4 GuestsOfKey: key_epoch 1 to 4294967295) | 53 |
| LogGetAnswer | `log_get` answer | 1 page: (1 Records: rest (1 End / 2 More) / 2 InPacks: through number from 1 / 3 Ends / 4 NoEnds / 5 Guests / 6 NoGuests) | 13 |
| LogNames | `conflict` body | 1 logs: 1 to 1000 times [16 bytes] | 17005 |
| MapGet | `map_get` question | 1 has: (1 Never / 2 Map: map {1 number: number from 1; 2 hash: 48 bytes}) | 66 |
| MapGetAnswer | `map_get` answer | 1 map: {1 number: number from 1; 2 hash: 48 bytes}; 2 body: (1 Same / 2 Map / 3 Seeds) | 66 |
| MapStale | `map_stale` refusal | 1 map: {1 number: number from 1; 2 hash: 48 bytes} | 64 |
| MemberAssert | `member_assert` question | none | 1 |
| MemberAssertAnswer | `member_assert` answer | 1 until: 0 to 253402300799 | 11 |
| MemberGet | `member_get` question | 1 space: (1 Unset / 2 Is: value 16 bytes); 2 who: (1 Device: device 16 bytes / 2 Member: member 16 bytes / 3 InGroup: member 16 bytes, group 16 bytes) | 58 |
| MemberGetAnswer | `member_get` answer | 1 head: {1 account: 16 bytes; 2 place: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}; 3 state: 48 bytes; 4 times: 48 bytes; 5 signed: 0 to 253402300799; 6 signer: 48 bytes; 7 signatures: 1 to 7168 bytes} | 7429 |
| MemberProof | `member_get` body | 1 entries: 0 to 32 times [{1 entry: 1 to 65536 bytes; 2 signatures: 1 to 7168 bytes; 3 cosigners: 0 to 16 times [{1 by: (1 Device: device 16 bytes / 2 Recovery: member 16 bytes, way (1 Code / 2 Contacts)); 2 signatures: 1 to 7168 bytes}]; 4 passkeys: 0 to 16 times [{1 passkey: 1 to 1023 bytes; 2 client_data: 1 to 16384 bytes; 3 authenticator_data: 1 to 16384 bytes; 4 signature: 1 to 1024 bytes}]; 5 names: (1 Unset / 2 Is: value 1 to 4096 bytes)}]; 2 size: 0 to 4294967296; 3 rows: 0 to 64 times [{1 row: 1 to 2048 bytes; 2 place: 0 to 4294967295; 3 path: 0 to 64 times [48 bytes]}]; 4 neighbours: (1 Unset / 2 Is: value {1 before: (1 Unset / 2 Is: value {1 row: 1 to 2048 bytes; 2 place: 0 to 4294967295; 3 path: 0 to 64 times [48 bytes]}); 2 after: (1 Unset / 2 Is: value {1 row: 1 to 2048 bytes; 2 place: 0 to 4294967295; 3 path: 0 to 64 times [48 bytes]})}) | 24322903 |
| MissingWraps | `space_key_get` body | 1 wraps: 0 to 1000 times [{1 kind: (1 MemberKey / 2 GroupKey / 3 SpaceKey / 4 Escrow / 5 Older / 6 Names / 7 Recovery); 2 recipient: 32 bytes}] | 38005 |
| NewHead | `head_set` body | 1 entry: 1 to 4096 bytes; 2 needs: 0 to 1025 times [{1 name: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 2 hash: 32 bytes}]; 3 freed: 0 to 1025 times [{1 name: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 2 hash: 32 bytes}] | 416159 |
| NewWraps | `keys_add` body | 1 keys: 0 to 1000 times [{1 kind: (1 MemberKey / 2 GroupKey / 3 SpaceKey / 4 Escrow / 5 Older / 6 Names / 7 Recovery); 2 epoch: 1 to 4294967295; 3 recipient: 32 bytes; 4 of: (1 Member: member 16 bytes / 2 Group: group 16 bytes / 3 Space: space 16 bytes / 4 Names); 5 envelope: 1 to 10240 bytes}]; 2 damaged: 0 to 32 times [{1 of: (1 Member: member 16 bytes / 2 Group: group 16 bytes / 3 Space: space 16 bytes / 4 Names); 2 place: {1 epoch: 1 to 4294967295; 2 kind: (1 MemberKey / 2 GroupKey / 3 SpaceKey / 4 Escrow / 5 Older / 6 Names / 7 Recovery); 3 recipient: 32 bytes}}] | 10310120 |
| NodeOrder | `node_order` question | 1 desk: (1 Store / 2 Machine); 2 what: (1 WhoAreYou / 2 CarryOut: order 1 to 65536, file 0 to 3145728) | 16 |
| NodeOrderAnswer | `node_order` answer | 1 salt: 32 bytes; 2 says: (1 Salt / 2 Answer) | 38 |
| NotFound | `not_found` refusal | 1 what: (1 Space / 2 Object / 3 Upload / 4 Link / 5 Request / 6 Person / 7 Group / 8 Log / 9 Restore / 10 Head) | 3 |
| NotReady | `not_ready` refusal | 1 wait: 1 to 3600000 | 7 |
| NotSealed | `not_sealed` refusal | 1 why: (1 BadMagic / 2 OtherVersion / 3 BadClass / 4 Sizes / 5 NotRandom / 6 TooShort) | 3 |
| ObjectDelete | `object_delete` question | 1 space: 16 bytes | 19 |
| ObjectDeleteAnswer | `object_delete` answer | 1 again: (1 Now / 2 Already) | 3 |
| ObjectGet | `object_get` question | 1 space: 16 bytes; 2 object: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes / 4 Restore: number number); 3 from: 0 to 4259840; 4 much: (1 ToTheEnd / 2 Bytes: count 1 to 4259840) | 198 |
| ObjectGetAnswer | `object_get` answer | 1 whole: 1 to 4259840; 2 hash: 32 bytes; 3 length: 0 to 4259840 | 48 |
| ObjectList | `object_list` question | 1 space: 16 bytes; 2 class: (1 Pack / 2 Repository / 3 Drop / 4 Records); 3 which: (1 There / 2 Hidden); 4 after: (1 Start / 2 Name: name (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes)); 5 most: 1 to 1000 | 194 |
| ObjectListAnswer | `object_list` answer | 1 rest: (1 End / 2 More) | 3 |
| ObjectLocate | `object_locate` question | 1 space: 16 bytes; 2 object: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 3 from: 0 to 4259840; 4 much: (1 ToTheEnd / 2 Bytes: count 1 to 4259840) | 198 |
| ObjectLocateAnswer | `object_locate` answer | 1 whole: 1 to 4259840; 2 hash: 32 bytes; 3 stripes: 0 to 1000 | 46 |
| ObjectNames | `not_found` body | 1 names: 1 to 1025 times [(1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes)] | 168105 |
| ObjectRestore | `object_restore` question | 1 space: 16 bytes | 19 |
| ObjectRestoreAnswer | `object_restore` answer | 1 again: (1 Now / 2 Already) | 3 |
| ObjectVerify | `object_verify` question | 1 space: 16 bytes | 19 |
| ObjectVerifyAnswer | `object_verify` answer | none | 1 |
| ObjectVerifyBody | `object_verify` body | 1 names: 1 to 1000 times [(1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes)] | 164005 |
| Objects | `object_list` body | 1 objects: 0 to 1000 times [{1 name: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 2 length: 1 to 4259840; 3 hash: 32 bytes; 4 time: 0 to 253402300799; 5 hidden_until: (1 Unset / 2 Is: value 0 to 253402300799); 6 needed: (1 Free / 2 Needed: by (1 Head / 2 Link / 3 Record) / 3 Unnamed: since 0 to 253402300799)}] | 241005 |
| OpenLink | `link_resolve` body | 1 link: 0 to 1152921504606846975; 2 space: 16 bytes; 3 kind: (1 File / 2 Selection / 3 FolderSnapshot / 4 FolderLive / 5 Version); 4 manifest: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 5 credential: 1 to 24576 bytes; 6 until: 0 to 253402300799; 7 rights: (1 Download / 2 PreviewOnly); 8 watermark: (1 Off / 2 On); 9 title: (1 Unset / 2 Is: value 1 to 512 bytes); 10 message: (1 Unset / 2 Is: value 1 to 4096 bytes); 11 key: (1 Unset / 2 Is: value 1 to 10240 bytes); 12 request: (1 Unset / 2 Is: value {1 id: 16 bytes; 2 key: 1 to 4096 bytes}); 13 comments: (1 Unset / 2 Is: value 16 bytes) | 43798 |
| Outcomes | `hold_set` body, `lock_set` body | 1 outcomes: 1 to 1000 times [(1 Now / 2 Waits: until 0 to 253402300799 / 3 NotThere / 4 Locked: held (1 Until: time 0 to 253402300799 / 2 LegalHold) / 5 NotKnown: why (1 Refused / 2 TooLong / 3 Unreadable / 4 Failed / 5 NoAnswer) / 6 Changed: hash 32 bytes / 7 WithoutEffect)] | 36005 |
| Overloaded | `overloaded` refusal | 1 others: 0 to 8 times [48 bytes] | 403 |
| OwnSpaces | `space_list` body | 1 spaces: 0 to 1000 times [{1 space: 16 bytes; 2 account: 16 bytes; 3 state: (1 InUse / 2 Archived: since 0 to 253402300799)}] | 49005 |
| PackCancel | `pack_cancel` question | 1 upload: 16 bytes | 19 |
| PackCancelAnswer | `pack_cancel` answer | 1 outcome: (1 Now / 2 NotThere / 3 Committed) | 3 |
| PackCommit | `pack_commit` question | 1 space: 16 bytes; 2 upload: 16 bytes; 3 name: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes) | 202 |
| PackCommitAnswer | `pack_commit` answer | 1 again: (1 Now / 2 Already); 2 time: 0 to 253402300799; 3 pieces: (1 Home: may_lose (1 NoServer / 2 OneServer / 3 TwoServers / 4 ThreeServers) / 2 NotHome: may_lose (1 NoServer / 2 OneServer / 3 TwoServers / 4 ThreeServers)) | 17 |
| PackPut | `pack_put` question | 1 space: 16 bytes; 2 pack: 16 bytes; 3 length: 1 to 4259840; 4 hash: 32 bytes; 5 map: {1 number: number from 1; 2 hash: 48 bytes}; 6 class: (1 Pack / 2 Repository / 3 Drop / 4 Records) | 143 |
| PackPutAnswer | `pack_put` answer | 1 upload: 16 bytes; 2 kept: (1 Enough / 2 All) | 21 |
| PackReceipts | `pack_commit` body | 1 receipts: 1 to 32 times [{1 text: {1 node: 48 bytes; 2 space: 16 bytes; 3 name: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 4 hash: 32 bytes; 5 parts: 1 to 32 times [0 to 31]; 6 map: {1 number: number from 1; 2 hash: 48 bytes}; 7 time: 0 to 253402300799}; 2 signatures: 1 to 7168 bytes; 3 public: 1 to 4096 bytes}] | 373892 |
| Ping | `ping` question | 1 nonce: 32 bytes | 36 |
| PingAnswer | `ping` answer | 1 load: (1 Free / 2 Busy / 3 Full); 2 says: (1 Alive / 2 Operator: node 48 bytes, map (1 Never / 2 Map: map {1 number: number from 1; 2 hash: 48 bytes}), release text of 0 to 64 bytes, uptime 0 to 253402300799, health (1 Good / 2 Weak / 3 Leaving), last (1 Known: value {1 index: number; 2 time: 0 to 253402300799} / 2 NotThere / 3 NotKnown: why (1 Refused / 2 TooLong / 3 Unreadable / 4 Failed / 5 NoAnswer) / 4 SignedByAnother)); 3 time: (1 Known: value {1 group: 0 to 65535; 2 time: 0 to 253402300799; 3 rows: 0 to 4294967296; 4 root: 48 bytes; 5 signer: 48 bytes; 6 signatures: 1 to 7168 bytes; 7 place: 0 to 4294967295; 8 path: 0 to 20 times [48 bytes]} / 2 NotThere / 3 NotKnown: why (1 Refused / 2 TooLong / 3 Unreadable / 4 Failed / 5 NoAnswer) / 4 SignedByAnother) | 8529 |
| PriceList | `price_list` question | none | 1 |
| PriceListAnswer | `price_list` answer | 1 sign_up: (1 Paid / 2 Free / 3 Invited); 2 list: (1 None / 2 Signed: number number from 1) | 15 |
| PromoteOrder | `space_promote` body | 1 space: 16 bytes; 2 home: 0 to 65535; 3 to: 0 to 65535; 4 head: (1 Never / 2 Head: number number from 1, hash 48 bytes); 5 by: (1 Admin: device 16 bytes / 2 Operator); 6 team: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}; 7 time: 0 to 253402300799 | 192 |
| PushRegister | `push_register` question | 1 reach: (1 Push / 2 NoPush / 3 Peer: address {1 device: 16 bytes; 2 peer: 32 bytes; 3 until: 0 to 253402300799; 4 signatures: 1 to 7168 bytes} / 4 NoPeer) | 7240 |
| PushRegisterAnswer | `push_register` answer | none | 1 |
| QuotaExceeded | `quota_exceeded` refusal | 1 line: (1 Storage / 2 Logs / 3 LogsOfOne / 4 Spaces / 5 SpacesOfOne); 2 used: number; 3 limit: number | 23 |
| ReceiptText | `pack_commit` body | 1 node: 48 bytes; 2 space: 16 bytes; 3 name: (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes); 4 hash: 32 bytes; 5 parts: 1 to 32 times [0 to 31]; 6 map: {1 number: number from 1; 2 hash: 48 bytes}; 7 time: 0 to 253402300799 | 410 |
| Record | `hold_set` body, `lock_set` body, `log_append` body, `object_delete` body, `object_restore` body | 1 text: 1 to 69632 bytes; 2 signatures: 1 to 7168 bytes; 3 passkeys: 0 to 16 times [{1 passkey: 1 to 1023 bytes; 2 client_data: 1 to 16384 bytes; 3 authenticator_data: 1 to 16384 bytes; 4 signature: 1 to 1024 bytes}] | 634125 |
| Records | `log_get` body | 1 records: 0 to 256 times [{1 number: number from 1; 2 time: 0 to 253402300799; 3 record: {1 text: 1 to 69632 bytes; 2 signatures: 1 to 7168 bytes; 3 passkeys: 0 to 16 times [{1 passkey: 1 to 1023 bytes; 2 client_data: 1 to 16384 bytes; 3 authenticator_data: 1 to 16384 bytes; 4 signature: 1 to 1024 bytes}]}; 4 without_effect: (1 Unset / 2 Is: value 0 to 253402300799)}] | 162344709 |
| ReplicaHas | `replicate_stream` body | 1 index: number | 11 |
| ReplicaStatus | `replica_status` question | 1 space: 16 bytes | 19 |
| ReplicaStatusAnswer | `replica_status` answer | 1 home: 0 to 65535; 2 replicas: 0 to 8 times [{1 region: 0 to 65535; 2 mode: (1 Later / 2 Together); 3 state: (1 Follows: head number from 1, behind 0 to 253402300799 / 2 Empty / 3 Silent: since 0 to 253402300799)}] | 231 |
| ReplicateStream | `replicate_stream` question | 1 home: 0 to 65535; 2 group: 0 to 65535; 3 epoch: number | 19 |
| ReplicateStreamAnswer | `replicate_stream` answer | 1 has: number | 11 |
| Replicated | `replicate_stream` body | 1 index: number; 2 thing: (1 Object: space 16 bytes, name (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes), version number from 1, length 1 to 4259840, hash 32 bytes, time 0 to 253402300799 / 2 Gone: space 16 bytes, name (1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes), version number from 1 / 3 Head: space 16 bytes, number number from 1, hash 48 bytes, value 1 to 4096 bytes / 4 Account: account 16 bytes, segment 1 to 1048576 bytes / 5 Nothing) | 1048612 |
| RequestCreate | `request_create` question | 1 space: 16 bytes | 19 |
| RequestRevoke | `request_revoke` question | 1 space: 16 bytes | 19 |
| RequestUpload | `request_upload` question | 1 request: 16 bytes; 2 drop: 16 bytes; 3 length: 1 to 4259840; 4 hash: 32 bytes; 5 sender: (1 Unset / 2 Is: value 1 to 7168 bytes); 6 first: (1 Unset / 2 Is: value 16 bytes) | 7272 |
| RequestUploadAnswer | `request_upload` answer | 1 outcome: (1 Now: pieces (1 Home: may_lose (1 NoServer / 2 OneServer / 3 TwoServers / 4 ThreeServers) / 2 NotHome: may_lose (1 NoServer / 2 OneServer / 3 TwoServers / 4 ThreeServers)) / 2 Already: pieces (1 Home: may_lose (1 NoServer / 2 OneServer / 3 TwoServers / 4 ThreeServers) / 2 NotHome: may_lose (1 NoServer / 2 OneServer / 3 TwoServers / 4 ThreeServers)) / 3 IdTaken / 4 Over / 5 TooManyFiles / 6 TooManyBytes / 7 OtherSender / 8 NoFirst / 9 TakenOut) | 7 |
| RestoreAsOf | `restore_as_of` question | 1 space: 16 bytes; 2 what: (1 SetBack: now number from 1, hash 48 bytes, from number from 1, without_the_gone (1 Off / 2 On) / 2 SignAgain) | 91 |
| RestoreAsOfAnswer | `restore_as_of` answer | 1 outcome: (1 SetBack: again (1 Now / 2 Already), number number from 1, hash 48 bytes, time 0 to 253402300799 / 2 Signed: again (1 Now / 2 Already) / 3 Missing: count number) | 73 |
| RestoreGet | `restore_get` question | 1 number: (1 Unset / 2 Is: value number); 2 of: (1 Own / 2 InSpace: space 16 bytes, account 16 bytes) | 50 |
| RestoreGetAnswer | `restore_get` answer | 1 found: (1 Here / 2 NotThere) | 3 |
| RetentionSet | `retention_set` question | 1 space: 16 bytes | 19 |
| RetryAfter | `retry_after` refusal | 1 wait: 1 to 3600000; 2 why: (1 Uploads / 2 Questions / 3 Node / 4 TooFew / 5 NoRoomWhileAway / 6 Time / 7 SetBack) | 9 |
| Returns | `object_restore` body | 1 outcomes: 1 to 1000 times [(1 There / 2 Erased / 3 NotThere / 4 NotKnown: why (1 Refused / 2 TooLong / 3 Unreadable / 4 Failed / 5 NoAnswer))] | 3005 |
| Revoked | `revoked` refusal | 1 what: (1 Device / 2 Member / 3 Account); 2 proof: (1 Follows / 2 NotHere) | 5 |
| RightProof | `forbidden` body, `space_key_get` body | 1 team: 0 to 32 times [{1 entry: 1 to 65536 bytes; 2 signatures: 1 to 7168 bytes; 3 cosigners: 0 to 16 times [{1 by: (1 Device: device 16 bytes / 2 Recovery: member 16 bytes, way (1 Code / 2 Contacts)); 2 signatures: 1 to 7168 bytes}]; 4 passkeys: 0 to 16 times [{1 passkey: 1 to 1023 bytes; 2 client_data: 1 to 16384 bytes; 3 authenticator_data: 1 to 16384 bytes; 4 signature: 1 to 1024 bytes}]; 5 names: (1 Unset / 2 Is: value 1 to 4096 bytes)}]; 2 space: 0 to 32 times [{1 entry: 1 to 16384 bytes; 2 signatures: 1 to 7168 bytes; 3 cosigners: 0 to 16 times [{1 by: (1 Device: device 16 bytes / 2 Recovery: member 16 bytes, way (1 Code / 2 Contacts)); 2 signatures: 1 to 7168 bytes}]; 4 passkeys: 0 to 16 times [{1 passkey: 1 to 1023 bytes; 2 client_data: 1 to 16384 bytes; 3 authenticator_data: 1 to 16384 bytes; 4 signature: 1 to 1024 bytes}]}]; 3 team_head: {1 account: 16 bytes; 2 place: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}; 3 state: 48 bytes; 4 times: 48 bytes; 5 signed: 0 to 253402300799; 6 signer: 48 bytes; 7 signatures: 1 to 7168 bytes}; 4 space_head: (1 Unset / 2 Is: value {1 account: 16 bytes; 2 space: 16 bytes; 3 place: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}; 4 times: 48 bytes; 5 log: (1 Never: restores number / 2 At: entry {1 number: number from 1; 2 hash: 48 bytes}, restores number); 6 signed: 0 to 253402300799; 7 signer: 48 bytes; 8 signatures: 1 to 7168 bytes}); 5 certificate: 1 to 12288 bytes | 46274174 |
| SessionRefresh | `session_refresh` question | none | 1 |
| SessionRefreshAnswer | `session_refresh` answer | none | 1 |
| ShardForward | `shard_forward` question | 1 token: 1 to 1024 bytes; 2 map: {1 number: number from 1; 2 hash: 48 bytes}; 3 shard: {1 stripe: 16 bytes; 2 place: 0 to 31; 3 length: 1 to 4194304; 4 hash: 32 bytes; 5 stripe_length: 1 to 4194304; 6 stripe_hash: 32 bytes}; 4 parity: 1 to 32 times [48 bytes] | 2800 |
| ShardForwardAnswer | `shard_forward` answer | 1 kept: (1 Stored / 2 NotHere / 3 Full / 4 AnotherIsThere) | 4 |
| ShardPut | `shard_put` question | 1 token: 1 to 1024 bytes; 2 map: {1 number: number from 1; 2 hash: 48 bytes}; 3 shard: {1 stripe: 16 bytes; 2 place: 0 to 31; 3 length: 1 to 4194304; 4 hash: 32 bytes; 5 stripe_length: 1 to 4194304; 6 stripe_hash: 32 bytes} | 1197 |
| ShardPutAnswer | `shard_put` answer | 1 kept: (1 Stored / 2 NotHere / 3 Full / 4 AnotherIsThere) | 4 |
| \1 | `log_get` body | 1 account: 16 bytes; 2 space: 16 bytes; 3 at: 0 to 253402300799; 4 ends: 0 to 20000 times [{1 log: 16 bytes; 2 end: {1 number: number from 1; 2 running: 48 bytes}}]; 5 signer: 48 bytes; 6 signatures: 1 to 7168 bytes | 1647274 |
| SignedPromote | `space_promote` body | 1 order: {1 space: 16 bytes; 2 home: 0 to 65535; 3 to: 0 to 65535; 4 head: (1 Never / 2 Head: number number from 1, hash 48 bytes); 5 by: (1 Admin: device 16 bytes / 2 Operator); 6 team: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}; 7 time: 0 to 253402300799}; 2 signatures: 1 to 7168 bytes; 3 passkeys: 0 to 16 times [{1 passkey: 1 to 1023 bytes; 2 client_data: 1 to 16384 bytes; 3 authenticator_data: 1 to 16384 bytes; 4 signature: 1 to 1024 bytes}] | 564680 |
| SignedRestore | `object_get` body, `restore_as_of` body, `restore_get` body | 1 number: number; 2 time: 0 to 253402300799; 3 of: (1 Storage / 2 Space: space 16 bytes); 4 rows: 0 to 4294967296; 5 root: 48 bytes; 6 signed: 1 to 4 times [{1 key: 48 bytes; 2 signatures: 1 to 7168 bytes}]; 7 shown: 0 to 3 times [{1 row: (1 TeamLog: account 16 bytes, seq number, hash 48 bytes / 2 SpaceChain: space 16 bytes, seq number, hash 48 bytes / 3 SpaceLog: space 16 bytes, number number from 1, hash 48 bytes / 4 EmptyLog: space 16 bytes); 2 place: 0 to 4294967295; 3 path: 0 to 64 times [48 bytes]; 4 before: number}] | 38899 |
| SpaceChainGet | `space_chain_get` question | 1 space: 16 bytes; 2 from: number; 3 most: 1 to 256 | 33 |
| SpaceChainGetAnswer | `space_chain_get` answer | 1 head: {1 account: 16 bytes; 2 space: 16 bytes; 3 place: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}; 4 times: 48 bytes; 5 log: (1 Never: restores number / 2 At: entry {1 number: number from 1; 2 hash: 48 bytes}, restores number); 6 signed: 0 to 253402300799; 7 signer: 48 bytes; 8 signatures: 1 to 7168 bytes}; 2 rows: 0 to 1000; 3 rest: (1 End / 2 More) | 7476 |
| SpaceChange | `grant_revoke` body, `grant_set` body, `request_create` body, `request_revoke` body, `retention_set` body, `space_create` body, `space_history_set` body, `space_key_rotate` body | 1 entry: {1 entry: 1 to 16384 bytes; 2 signatures: 1 to 7168 bytes; 3 cosigners: 0 to 16 times [{1 by: (1 Device: device 16 bytes / 2 Recovery: member 16 bytes, way (1 Code / 2 Contacts)); 2 signatures: 1 to 7168 bytes}]; 4 passkeys: 0 to 16 times [{1 passkey: 1 to 1023 bytes; 2 client_data: 1 to 16384 bytes; 3 authenticator_data: 1 to 16384 bytes; 4 signature: 1 to 1024 bytes}]}; 2 keys: 0 to 1000 times [{1 kind: (1 MemberKey / 2 GroupKey / 3 SpaceKey / 4 Escrow / 5 Older / 6 Names / 7 Recovery); 2 epoch: 1 to 4294967295; 3 recipient: 32 bytes; 4 of: (1 Member: member 16 bytes / 2 Group: group 16 bytes / 3 Space: space 16 bytes / 4 Names); 5 envelope: 1 to 10240 bytes}]; 3 ends: (1 Unset / 2 Is: value {1 account: 16 bytes; 2 space: 16 bytes; 3 at: 0 to 253402300799; 4 ends: 0 to 20000 times [{1 log: 16 bytes; 2 end: {1 number: number from 1; 2 running: 48 bytes}}]; 5 signer: 48 bytes; 6 signatures: 1 to 7168 bytes}); 4 guests: (1 Unset / 2 Is: value {1 places: 1 to 1024 times [{1 account: 16 bytes; 2 place: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}}]}) | 12745480 |
| SpaceCreate | `space_create` question | 1 space: 16 bytes | 19 |
| SpaceHistorySet | `space_history_set` question | 1 space: 16 bytes | 19 |
| SpaceKeyGet | `space_key_get` question | 1 of: (1 Owner / 2 Space: space 16 bytes / 3 Group: group 16 bytes / 4 Note / 5 Missing: of (1 Member: member 16 bytes / 2 Group: group 16 bytes / 3 Space: space 16 bytes / 4 Names) / 6 Request: space 16 bytes, request 16 bytes); 2 from: 1 to 4294967295; 3 after: (1 Unset / 2 Is: value {1 epoch: 1 to 4294967295; 2 kind: (1 MemberKey / 2 GroupKey / 3 SpaceKey / 4 Escrow / 5 Older / 6 Names / 7 Recovery); 3 recipient: 32 bytes}) | 91 |
| SpaceKeyGetAnswer | `space_key_get` answer | 1 rest: (1 End / 2 More) | 3 |
| SpaceKeyRotate | `space_key_rotate` question | 1 space: 16 bytes | 19 |
| SpaceList | `space_list` question | 1 which: (1 Mine / 2 WithoutManager: without (1 Unset / 2 Is: value 16 bytes)); 2 after: (1 Unset / 2 Is: value 16 bytes) | 43 |
| SpaceListAnswer | `space_list` answer | 1 rest: (1 End / 2 More: after 16 bytes) | 21 |
| SpacePromote | `space_promote` question | 1 space: 16 bytes | 19 |
| SpacePromoteAnswer | `space_promote` answer | 1 again: (1 Now / 2 Already); 2 head: (1 Never / 2 Head: number number from 1); 3 time: 0 to 253402300799 | 25 |
| SpaceRow | `space_chain_get` body | 1 seq: number; 2 time: 0 to 253402300799; 3 entry: {1 entry: 1 to 16384 bytes; 2 signatures: 1 to 7168 bytes; 3 cosigners: 0 to 16 times [{1 by: (1 Device: device 16 bytes / 2 Recovery: member 16 bytes, way (1 Code / 2 Contacts)); 2 signatures: 1 to 7168 bytes}]; 4 passkeys: 0 to 16 times [{1 passkey: 1 to 1023 bytes; 2 client_data: 1 to 16384 bytes; 3 authenticator_data: 1 to 16384 bytes; 4 signature: 1 to 1024 bytes}]} | 696003 |
| Stripe | `object_locate` body | 1 id: 16 bytes; 2 length: 1 to 4194304; 3 hash: 32 bytes; 4 shards: 0 to 32 times [{1 place: 0 to 31; 2 node: 48 bytes}] | 1823 |
| TeamChange | `device_remove` body, `team_log_append` body | 1 entries: 1 to 4 times [{1 entry: 1 to 65536 bytes; 2 signatures: 1 to 7168 bytes; 3 cosigners: 0 to 16 times [{1 by: (1 Device: device 16 bytes / 2 Recovery: member 16 bytes, way (1 Code / 2 Contacts)); 2 signatures: 1 to 7168 bytes}]; 4 passkeys: 0 to 16 times [{1 passkey: 1 to 1023 bytes; 2 client_data: 1 to 16384 bytes; 3 authenticator_data: 1 to 16384 bytes; 4 signature: 1 to 1024 bytes}]; 5 names: (1 Unset / 2 Is: value 1 to 4096 bytes)}]; 2 keys: 0 to 1000 times [{1 kind: (1 MemberKey / 2 GroupKey / 3 SpaceKey / 4 Escrow / 5 Older / 6 Names / 7 Recovery); 2 epoch: 1 to 4294967295; 3 recipient: 32 bytes; 4 of: (1 Member: member 16 bytes / 2 Group: group 16 bytes / 3 Space: space 16 bytes / 4 Names); 5 envelope: 1 to 10240 bytes}]; 3 note: (1 Unset / 2 Is: value 1 to 1048576 bytes) | 14353539 |
| TeamLogAppend | `team_log_append` question | 1 adding: (1 Member / 2 Invited: account 16 bytes, member 16 bytes / 3 First: account 16 bytes, voucher (1 Unset / 2 Is: value 32 bytes) / 4 Recovering) | 57 |
| TeamLogGet | `team_log_get` question | 1 from: number; 2 most: 1 to 256; 3 reading: (1 Member / 2 Recovering) | 17 |
| TeamLogGetAnswer | `team_log_get` answer | 1 head: {1 account: 16 bytes; 2 place: {1 seq: number; 2 hash: 48 bytes; 3 restores: number}; 3 state: 48 bytes; 4 times: 48 bytes; 5 signed: 0 to 253402300799; 6 signer: 48 bytes; 7 signatures: 1 to 7168 bytes}; 2 rows: 0 to 1000; 3 rest: (1 End / 2 More) | 7435 |
| TeamRow | `team_log_get` body | 1 seq: number; 2 time: 0 to 253402300799; 3 entry: {1 entry: 1 to 65536 bytes; 2 signatures: 1 to 7168 bytes; 3 cosigners: 0 to 16 times [{1 by: (1 Device: device 16 bytes / 2 Recovery: member 16 bytes, way (1 Code / 2 Contacts)); 2 signatures: 1 to 7168 bytes}]; 4 passkeys: 0 to 16 times [{1 passkey: 1 to 1023 bytes; 2 client_data: 1 to 16384 bytes; 3 authenticator_data: 1 to 16384 bytes; 4 signature: 1 to 1024 bytes}]; 5 names: (1 Unset / 2 Is: value 1 to 4096 bytes)} | 749259 |
| UnmanagedSpaces | `space_list` body | 1 spaces: 0 to 1000 times [{1 space: 16 bytes; 2 state: (1 InUse / 2 Archived: since 0 to 253402300799); 3 others: (1 SomebodyIsIn / 2 Nobody)}] | 33005 |
| UnsupportedVerb | `unsupported_verb` refusal | none | 1 |
| Watch | `watch` question | 1 cursor: 0 to 64 times [{1 group: 0 to 65535; 2 epoch: number; 3 index: number}]; 2 first: number | 1614 |
| WatchAnswer | `watch` answer | 1 alive: 1 to 315360000 | 7 |
| WatchNews | `watch` body | 1 at: {1 group: 0 to 65535; 2 epoch: number; 3 index: number}; 2 news: (1 HeadChanged: space 16 bytes, number number from 1 / 2 TeamLog: account 16 bytes, seq number, op text of 0 to 64 bytes, subject (1 Account / 2 Member: member 16 bytes / 3 Device: device 16 bytes) / 3 SpaceLog: space 16 bytes / 4 Revoked: what (1 Device: device 16 bytes / 2 Member: member 16 bytes) / 5 KeyEpoch: of (1 Space: space 16 bytes / 2 Group: group 16 bytes), epoch 1 to 4294967295 / 6 PolicyChanged: epoch 0 to 4294967295 / 7 InboxItem: request 16 bytes, waiting number / 8 ObjectsWritten: space 16 bytes, names 1 to 64 times [(1 Pack: id 16 bytes / 2 Repository: name text of 1 to 160 bytes / 3 Drop: request 16 bytes, drop 16 bytes)] / 9 PeerOnline: address {1 device: 16 bytes; 2 peer: 32 bytes; 3 until: 0 to 253402300799; 4 signatures: 1 to 7168 bytes} / 10 LinkUsed: link 0 to 1152921504606846975, downloads number / 11 Resync / 12 Differ: spans 0 to 256 times [{1 from: 16 bytes; 2 to: 16 bytes}] / 13 Alive / 14 KeyArrived: at (1 Account: account 16 bytes / 2 Space: space 16 bytes) / 15 KeyAwaited: at (1 Account: account 16 bytes / 2 Space: space 16 bytes)) | 10545 |
| WatchWish | `watch` body | 1 wish: (1 Spaces: wanted 1 to 1000 times [{1 space: 16 bytes; 2 level: (1 Off / 2 Notify / 3 Sync / 4 Live)}] / 2 Compare: ranges 1 to 256 times [{1 from: 16 bytes; 2 to: 16 bytes; 3 fingerprint: 32 bytes}]) | 21007 |
| WrappedKeys | `space_key_get` body | 1 keys: 0 to 1000 times [{1 kind: (1 MemberKey / 2 GroupKey / 3 SpaceKey / 4 Escrow / 5 Older / 6 Names / 7 Recovery); 2 epoch: 1 to 4294967295; 3 recipient: 32 bytes; 4 of: (1 Member: member 16 bytes / 2 Group: group 16 bytes / 3 Space: space 16 bytes / 4 Names); 5 envelope: 1 to 10240 bytes}] | 10308005 |
| WrapsAdded | `keys_add` body | 1 outcomes: 0 to 1000 times [(1 Stored / 2 AlreadyThere / 3 NotNewest / 4 NoClaim / 5 KeyDue / 6 Unsound: why (1 Suite / 2 Recipient / 3 Context / 4 Signer / 5 Signature))]; 2 damaged: 0 to 32 times [(1 Noted / 2 NotYours / 3 NotThere / 4 TooOften)] | 3040 |

### 2.5 table: the signed documents and the bytes a signature covers

Somebody with another library can check each of these documents with what stands here. `libs/creds/tests/vectors/by_hand.py` does it with OpenSSL.

**The document's bytes.** The first six are CBOR maps in the deterministic form of RFC 8949 section 4.2.1, with the numbers here as keys. A field with
`?` is left out when there is nothing to say. Key 0 lists the keys that a reader has to know: a reader that does not know one of them refuses the
document. Times are seconds since 1970. The others are the named values one after the other, 16 bytes each unless the row says otherwise.
H48(name, part) is SHA-384 over `"azlin-hash48-v1"`, a zero byte, then the name and the part, each behind its length in 8 bytes, the lowest first.

| Signed document | Domain | Signed by | The bytes |
|---|---|---|---|
| Certificate of a credential key | `azlin-credential-cert-v1` | the metadata group's identity key | 1 metadata group; 2 number of the key; 3 the credential key: 2626 bytes; 4 id of the identity key: 48 bytes; 5 first second; 6 first second after it |
| Credential | `azlin-credential-v3` | the metadata group's credential key | 0 `[13]`, or `[12, 13]` when 12 is there; 1 account: 16 bytes; 2 member: 16 bytes; 3 device?: 16 bytes; 5 policy epoch; 6 scopes?: list of [1, link] / [2, request] / [3, log] / [4, space, 1 read + 2 write + 4 manage], ids of 16 bytes, or [5] alone for a recovery; 7 issued; 8 expires; 9 number of the credential key; 10 nonce: 16 bytes; 11 single sign-on?: {1 provider: text; 2 time}; 12 hardware key?: {1 kind: 1 P-256; 2 chip; 3 point: 65 bytes}; 13 holder: {1: 1 a key, 2 whoever has it; 2 id of that key?: 48 bytes}; 14 place in the team log: {1 number of the entry; 2 its hash: 48 bytes; 3 number of the newest restore} |
| Member assertion | `azlin-member-assert-v2` | the metadata group's credential key | 1 account: 16 bytes; 2 member: 16 bytes; 3 device: 16 bytes; 4 role: text; 5 groups: list of 16 bytes, sorted; 6 issued; 7 expires; 8 id of the holder's key: 48 bytes; 9 place in the team log: as in a credential |
| An assertion is shown | `azlin-shown-v1` | the holder of the assertion | 1 the paper: H48(`azlin-paper-v1`, the document's bytes of the assertion); 2 to whom: [1, the connection's exporter: 64 bytes, which end the holder is: 1 the caller, 2 the answerer] / [2, the room: text, H48 of the holder's key in this room: 48 bytes] / [3, the service: text, its challenge: 16 bytes] |
| Entitlement | `azlin-entitlement-v3` | the payments key | 1 for whom: [1, account: 16 bytes] / [2, H48(`azlin-invitation-v1`, the secret of 32 bytes)]; 2 kind: text; 3 seats; 4 quota in bytes; 5 retention in days; 6 features: list of text, sorted; 7 paid until?: the first second of a day, always there in an invitation; 8 state: text; 9 regions: list of numbers, sorted; 10 issued: the first second of a day; 11 version |
| Probe of a new key | `azlin-key-probe-v1` | that key | 1 which: 0 identity key, 1 credential key; 2 metadata group; 3 number of the key; 4 id of the key: 48 bytes |
| Refresh with the device's key | `azlin-refresh-v2` | the device's key | account, device, one byte that says whether it has a credential, the nonce of that one (16 bytes, or zeroes), how often it has asked since (4 bytes, the big end first), the connection's exporter (RFC 8446 section 7.5): 64 bytes |
| Refresh of an app | `azlin-app-refresh-v2` | the app's key | account, member, the connection's exporter: 64 bytes |
| Somebody comes back | `azlin-recovery-v1` | the key of the recovery way | account, member, the connection's exporter: 64 bytes; the same bytes for the refresh and for `hello` |
| `hello` of a device | `azlin-hello-v1` | the device's key | account, device, the connection's exporter: 64 bytes |
| `hello` of an app | `azlin-app-hello-v1` | the app's key | account, member, the connection's exporter: 64 bytes |

**What is signed.** Every number is big-endian, `u16` has two bytes, `u32` four and `u64` eight; `||` puts one after the other. Both algorithms sign the
same bytes: Ed25519 as it is, ML-DSA-87 with an empty context.

| Name | Bytes |
|---|---|
| `inner` | the domain in ASCII, a zero byte, the document's bytes |
| `part(a)` | `u16` a, the number of the algorithm: 1 Ed25519, 3 ML-DSA-87; `u16` 1, its version |
| `name(a)` | the first 16 bytes of SHA-384(`part(a)`, the public key of this algorithm) |
| signed bytes | `"AZXSIG"`, a byte 1, `u16` 3 for the suite; `u16` 28, `"azlin-seams signature set v1"`; `u16` 2; `part(1)`, `u16` 32, `name(1)` as 32 hex digits; `part(3)`, `u16` 32, `name(3)` as 32 hex digits; `u64` the length of `inner`, `inner` |
| signature set, 4765 bytes | `"AZX"`, a byte 2, a byte 1, `u16` 3, `name(1)`, a zero byte; `u16` 2; `part(1)`, `name(1)`, `u32` 64, the Ed25519 signature; `part(3)`, `name(3)`, `u32` 4627, the ML-DSA-87 signature |
| public key, 2626 bytes | `u16` 3, the Ed25519 key of 32 bytes, the ML-DSA-87 key of 2592 bytes |
| id of a key, 48 bytes | SHA-384(`"azlin-signer-id-v1"`, a zero byte, the 2626 bytes of the public key) |

### 2.6 table: the three write modes compared (also in bullets in architecture.md)

| | Client bytes | Client connections | Coding CPU | Node NIC load | Hotspot |
|---|---|---|---|---|---|
| (a) | 1.5x | 6 nodes | client | spread by placement | none |
| (b) | 1.0x | 1 node | ingest node | ingest node: 1x in + 1.5x out | small: each client uses its nearest node |
| (c) | 1.0x | 4 nodes | parity node | spread; 1.25x internal | none |

### 2.8 table: the client optimizations (also in bullets in architecture.md)

| Optimization | What it buys | Note |
|---|---|---|
| SIMD Reed-Solomon (`reed-solomon-simd`) and SIMD BLAKE3 | coding and hashing at memory speed | the `ec` layout moves into `azlin-proto`, one implementation for client and node |
| Pipelined read -> compress -> encrypt -> code -> send, pooled aligned buffers | no stalls or per-chunk allocation | |
| Connection striping: 2-4 QUIC connections per node | several server cores per client | userspace QUIC is bound to one core per connection (KIT: quinn 8.22 Gbit/s on one core) |
| 0-RTT on resumption for shard verbs | no handshake round trip on reconnect | shard writes are idempotent; off until a resumed connection proves the node (2.3) |
| BBR and BDP-sized flow-control windows | full rate on long, fat paths | a noq option |
| UDP GSO/GRO on Linux, batched send on macOS | far fewer syscalls per gigabit | macOS batching in noq (unverified) uses a private API, so Apple builds ship without it |
| Multipath QUIC (noq) | aggregate interfaces, survive network switches | not on the critical path |
| Hedged reads, per-upload mode choice | tail latency, throughput | 2.6, 2.7 |
| **Bufferbloat-aware congestion control**: background sync uses a delay-based scavenger (LEDBAT++-like) paced under the measured bottleneck; foreground transfers use BBR | the uplink stays near full without wrecking the household's latency | measured on the owner's line (2.9); quinn's controllers are pluggable, noq (check) |
| **No per-file round trips**: small files packed, many operations in flight, one commit for many files | a round trip under load cost ~335 ms on a bufferbloated line **est.** | |

### 2.8 table: the node optimizations (summarised in architecture.md)

| Optimization | What it buys | Note |
|---|---|---|
| XDP prefilter and first-packet gate on the QUIC port | junk dropped before the kernel allocates anything | section 3 |
| One noq endpoint per core with `SO_REUSEPORT`, steered by an eBPF reuseport program reading a worker id from the server-issued connection ID | QUIC over all cores | the same CID carries the gate tag; prior art: Meta (from memory) |
| AES-128-GCM preferred for QUIC (aws-lc-rs) | the Silver 4108 has AES-NI | no VAES/GFNI on Skylake-SP (from memory) |
| AVX-512 BLAKE3 and RS | mode b/c coding stays cheap | |
| NUMA pinning: RX queues, workers and disk writers on the NIC's and HBA's socket; IRQ affinity set by init | no cross-socket traffic | |
| Busy polling and NAPI knobs | lower latency at high packet rates | off by default |
| `O_DIRECT` aligned appends | no page-cache churn | reads already `O_DIRECT` |
| io_uring as a backend inside the disk actor (2.15; owner: D15 revisited) | queue depth without threads, buffers registered from the start-time pool, a write and its `fdatasync` linked in one submission | behind the disk interface, chosen only if it measures better; `kernel.io_uring_disabled=1` with `io_uring_group` = s3d's group, opcodes limited to the actor's (`IORING_REGISTER_RESTRICTIONS`), Linux 6.6+ (check on the pinned series) |
| `MSG_ZEROCOPY` on large GSO sends | no kernel copy for outgoing shard reads | only for sends of 64 KiB and more **est.**; its completion notices cost CPU, so it must measure better |
| One signature per group commit (Merkle root over one fdatasync's shards) | fewer Ed25519 signatures | ~4 % of a core at line rate **est.**; optional |
| Repair, backfill and rebalance inside `wg0` (framed RPC, `sendfile`, the bulk class of 3.6) | one in-kernel crypto pass, no userspace copy | TCP only inside the tunnel; nodes |
| UDP socket buffers sized for one socket per core: `net.core.rmem_max` and `wmem_max`, `SO_RCVBUF` and `SO_SNDBUF` on each endpoint socket, `netdev_max_backlog`, set by init | no drops in the socket queue that every connection of a core shares | sizes from the lab (12); drops show as `udp_rcvbuf_drops` in `tele` (4.3) |
| AF_XDP under noq | kernel-bypass receive: more packets per core, less CPU | research, only if the lab shows the kernel's UDP path as the bottleneck; it does not raise the connection count (2.5); with `SO_PREFER_BUSY_POLL` it comes close to DPDK but costs a busy-polling core; the kernel keeps the NIC, so WireGuard and nftables traffic still flows |
| In-kernel QUIC (the `net/quic` series) | fewer copies | research, last: unmerged, first numbers slower than kTLS and TCP |

### 2.9 table: the measurement of the home line (macOS networkQuality) (also in bullets in architecture.md)

| Measure | Value |
|---|---|
| upload throughput (16 flows) | 24.0 Mbit/s (3.0 MB/s) |
| idle round trip | 10-15 ms |
| round trip of other connections while uploading | median 335 ms, max 1.6 s |
| round trip inside the loaded flows | median 1.4 s, max 15.8 s |
| responsiveness under load | 11 RPM: severe bufferbloat |

### 2.9 table: estimated upload times for one user on this line (also in bullets in architecture.md)

| Upload | Bytes on the uplink | 1 GB | 10 GB | 100 GB |
|---|---|---|---|---|
| photos and video, mode b or c | 1.0x | ~6 min | ~58 min | ~9.7 h |
| the same, mode a | 1.5x | ~9 min | ~1.5 h | ~14.6 h |
| documents and code (~3x compression, D17), mode b or c | ~0.33x | ~2 min | ~19 min | ~3.2 h |
| content already stored | metadata only | seconds | seconds | seconds |

### 2.11 table: the rules for the default class (4+2), by stage (also in bullets in architecture.md)

| Stage | `max_per` datacenter / server / disk | Used whole |
|---|---|---|
| 1 server | 6 / 6 / 1 | - |
| 3 servers, 1 datacenter | 6 / 2 / 1 | servers |
| 3 datacenters × 1 server | 2 / 2 / 1 | datacenters, servers |
| 3 datacenters × 2 servers | 2 / 1 / 1 | datacenters, servers |
| 3 datacenters × 3+ servers | 2 / 1 / 1 | datacenters |
| 4+ datacenters | 2 / 1 / 1 | - (3 of 4 chosen by weight) |

### 2.11 table: what moves when something joins or leaves (also in bullets in architecture.md)

| Event | Change | What moves | Roughly |
|---|---|---|---|
| a disk joins server S | disk `In` | shards from S's other disks onto it (local copies); with 3+ servers per datacenter also from S's peers | the new disk's share of S |
| a disk fails | overlay marks it out after 10 min | its shards are rebuilt on the next candidates | all its shards, k reads each |
| a disk retires | `Draining` (weight 0), then `Out` | copied to the next candidates while it still serves | all its shards, 1 read each |
| a server joins a datacenter that has 2 | the level becomes "choose" | a third of the datacenter's shards, inside it | 1/3 of the datacenter |
| a server is lost | overlay out after 1 h; a server alone in its datacenter only as a datacenter (never automatically) | rebuilt in its datacenter if one has room, else on the other server (relaxed rule) | its shards × k reads |
| a fourth datacenter joins | rule: 3 of 4 by weight | about a quarter of all shards | 1/4 of all |
| one server -> three servers | new rule | 4 of each stripe's 6 shards move | 2/3 of all |

# R04 tables (sections 2.12 to 2.17): every table of the range, verbatim

Source: planning/architecture.md snapshot lines 1061-1575. Cells are copied without edits (the Needle v2 table keeps its
original layout). The bullet versions are in architecture.md.

### 2.12 table: retries (failure and what happens)
(also in bullets in architecture.md)

| Failure | What happens |
|---|---|
| a shard write times out | retry the same `(stripe, position)`; after 2 failures, the next candidate |
| a receipt was lost | the retry returns the same receipt |
| the writer's map is old | fetch the new map, recompute the candidates, resend only positions whose disk changed |
| the connection drops mid-object | resume from the journal |
| the commit's answer was lost | resend the commit with the same session; the metadata group answers with the first result |
| the session expires uncommitted | the metadata group queues deletes for every stripe id it could have used (2.16) |

### 2.13 table: the states a disk tracks per `(pg, position)`
(also in bullets in architecture.md)

| State | Meaning | What the disk does |
|---|---|---|
| active | assigned and complete | serve |
| backfilling | assigned, stripes missing, the old holder alive | copy them from the old holder (1 read each) |
| recovering | assigned, stripes missing, no live holder | rebuild from k other positions (k reads each) |
| stray | holds shards it is no longer assigned | serve reads; delete once the new holder reports it settled |
| substitute | holds shards for a down home | push home when the home is back |

### 2.13 table: scrub checks (light, deep, codeword audit)
(also in bullets in architecture.md)

| Check | What | How often | Cost |
|---|---|---|---|
| light | the members of a PG compare a set digest of their stripe ids (a sum of `BLAKE3(id)`, kept in each disk's index); a mismatch: exchange lists, missing shards go to repair | daily | almost none |
| deep | each disk reads every needle and checks its BLAKE3 locally; a mismatch counts as missing | every 4 weeks per disk at a fixed background rate | ~4 days of background time per pass for a 16 TB disk at ~50 MB/s **est.** |
| codeword audit | read all shards of a sample of stripes, decode, compare with the stripe's BLAKE3 | continuously, ~0.1 % of stripes a week | small |

### 2.13 table: rebuild time and durability (4+2, 16 TB disks)
(also in bullets in architecture.md)

| Node uplink | Refill one 16 TB disk (64 TB read) | Window while a PG is at k of k + m | Chance per year of losing some stripes |
|---|---|---|---|
| 1 Gbit/s | ~12 days | ~4 h | ~8 × 10^-5 **est.** |
| 10 Gbit/s | ~36 h | ~30 min | ~1 × 10^-6 **est.** |
| one server, healed locally into free space | 15-31 h at 75-85 % fill | 8-16 h | ~3 × 10^-8 to 2 × 10^-7 from disks; the server itself dominates (2.17) |

### 2.14 table: admission checks (the disk is refused when)
(also in bullets in architecture.md)

| Check | Why |
|---|---|
| `/sys/block/<d>/queue/zoned` is not `none` | host-managed or host-aware SMR |
| rotational and ATA IDENTIFY reports TRIM | almost always drive-managed SMR |
| the model is on the SMR list (WD EFAX, Seagate DM00x, ...) | DM-SMR without TRIM exists |
| SMART 5 above a small threshold, or 187, 197 or 198 above 0 | Backblaze's predictors: 76.7 % of failed drives showed one |
| SMART 188 growing, or 199 after reseating | cabling, backplane or a failing drive |
| SMART health "failed", or a failed self-test | |
| not an enterprise CMR model (an allow-list of model families) (owner) | 24/7 firmware, vibration tolerance with 12 disks in one chassis, CMR guaranteed |

### 2.15 table: Needle v2 header layout (offset, field, bytes, meaning)
(summarized in architecture.md; the full layout is only here)

| Offset | Field | Bytes | Meaning |
|---|---|---|---|
| 0 | `AZLN` | 4 | magic |
| 4 | version | 1 | 2 |
| 5 | flags | 1 | bit 0: tombstone (a delete record, no payload; it carries the hash of the shard it kills); bit 1: void (found torn after a crash and marked in place, so a walk goes on past it and a rebuilt index makes the same decision) |
| 6 | position | 1 | which shard of the stripe |
| 7 | k, m | 1 | 4 bits each: a rebuild knows the scheme without asking |
| 8 | payload length | 4 | |
| 12 | bucket id | 8 | for garbage collection and quotas |
| 20 | stripe id | 16 | also picks the placement group |
| 36 | stripe length | 4 | a rebuild cuts its result to it |
| 40 | epoch | 8 | the map epoch the shard was placed under |
| 48 | placement group | 4 | the index is ordered by it |
| 52 | written at | 8 | unix seconds, kept so a rebuilt index equals the one it replaces |
| 60 | shard BLAKE3 | 32 | of the payload |
| 92 | stripe BLAKE3 | 32 | of the whole stripe: any rebuild checks its result |
| 124 | CRC32C | 4 | over bytes 0..124 |

### 2.15 table: XFS and block-layer settings
(also in bullets in architecture.md)

| Setting | Value | Why |
|---|---|---|
| mkfs `-m crc=1,finobt=1` | keep | metadata checksums |
| mkfs `-m reflink=0` | add | extents are never shared |
| mkfs `-K` | add | no discard pass at mkfs on CMR HDDs |
| mkfs agcount, log size, inode size | defaults | they scale with the device; a few large files need nothing else |
| mount `noatime`, `logbsize=256k` | keep | no metadata writes on reads; larger log buffers for batches |
| `allocsize`, `largeio`, `swalloc`, `discard` | no | irrelevant with fallocate'd volumes; CMR gains nothing from discard |
| I/O scheduler | `mq-deadline` | sorts by position with bounded latency |
| `read_ahead_kb` | **128** (today 4096) | shards are random 1 MiB reads; a 4 MiB read-ahead reads up to 4x what is needed |
| `posix_fadvise(RANDOM)` on volume read handles | add | scrub and compaction issue their own large reads |
| `vm.dirty_bytes` / `dirty_background_bytes` | 512 MiB / 64 MiB | small, so background writers cannot stall foreground fsyncs |
| background writers | `sync_file_range` + periodic `fdatasync` every few MB | same reason |

### 2.16 table: `meta.db` tables
(also in bullets in architecture.md)

| Table | Content |
|---|---|
| `objects` | space, key, version, size, times, tombstone, retention and lock state, the stripe list `(stripe id, length, stripe BLAKE3, epoch hint)` |
| `sessions` | session id, space, nonce, reserved bytes, stripe limit, expiry |
| `heads` | each space's CAS register and its history |
| `logs` | the append logs' small records before compaction (5.13) |
| `deletes` | `(pg, stripe, bucket, at)`: the delete queue each PG's members consume |
| `degraded` | stripes acked with missing positions |
| `bucket_usage` | stored bytes and objects per bucket, plus reserved bytes |
| `liveness` | the overlay (2.11) |
| `orphans` | sessions that ended without a commit, with nonce and stripe limit |

### 2.16 table: garbage: who decides what
(also in bullets in architecture.md)

| Layer | Who decides | When | Grace |
|---|---|---|---|
| packs no version references | **the client's prune** (5.7): `object_delete` after publishing the removal to the index | after its grace | longer than any upload session |
| deleted objects | **retention** (D38, D48): hidden 72 h, restorable; purged after the retention period | retention tick | 72 h + the period; nothing purges early; locks hold |
| stripes of purged objects | **the metadata group**: rows in `deletes` per PG | at purge | - |
| shards of deleted stripes | **the PG's members** consume their `deletes` rows, append tombstones and ack; rows go when all members acked | minutes | - |
| shards nobody will ask for (failed writes, expired sessions, missed deletes) | **Bloom sweep**: weekly, the metadata group sends each disk a Bloom filter of the live stripe ids per PG; the disk drops shards not in it | weekly | only shards written more than 7 days before the filter's snapshot |
| dead bytes in volumes | **compaction** (2.15) | idle time | volumes above 30 % dead |

### 2.16 table: metadata protection (store, where, damage found by, comes back from)
(also in bullets in architecture.md)

| Store | Where | Damage is found by | Comes back from |
|---|---|---|---|
| the Raft log | SSD + a mirror on one HDD | a BLAKE3 per row, checked on every read; a write count per copy compared at open | the other copy |
| `meta.db` | SSD | SQLite's quick check at start and hourly | the newest verified snapshot + the log replayed after it |
| Raft snapshots | SSD + mirror (newest two each), off-site (a full one daily, hourly increments, 48 hours kept) | their BLAKE3 | the previous one, the mirror's, the off-site one |
| per-disk indexes | SSD or the data disk | quick check on open | the hourly copy on the data disk + a scan of the volumes since; else the needles alone (~22 h for a full 16 TB disk at ~200 MB/s **est.**) |
| the node's caches (control data, map) | first data disk, written atomically | parse errors; the map's hash and signature chain | the next read of `ctl`; the map from any node |
| the control databases | Turso | Turso's replicas | Turso's point-in-time restore (14 days on its Scaler plan, recommended once paying customers exist), plus our own daily encrypted export into the off-site copy |
| a space's repository | the bucket | authenticated encryption, the client | its own history, retention, the client's local copy |
| map and release keys | the owner's Mac, in the Keychain, a biometric for every signature; never in CI or the secrets repo (D60) | - | the release key's 2-of-3 shares (phone, a sealed file in a safe, paper); the offline next key, kept whole; the offline root vouches for new map-key generations (2.19) |
| the payments key | the payments machine | - | its 2-of-3 shares, kept like the release key's (2.4) |
| the back-office secrets and the backup's age recipients | the encrypted secrets repo (D26) | - | its clones and the printed age identity |

### 2.17 table: the stages (hardware, rule, survives, does not survive)
(also in bullets in architecture.md)

| Stage | Hardware | Rule | Survives | Does not survive |
|---|---|---|---|---|
| 0 | 1 server, 12 disks, + off-site copy | 6 / 6 / 1 | any 2 dead disks (healed into free space in 5-31 h); a fire, theft or cancelled contract loses only the copy's lag | the server: offline until fixed or restored (3-10 days from the copy) |
| 0+ | the same with its free bays filled (17 disks) | 6 / 6 / 1 | as stage 0; heals a dead disk at up to 85 % fill | as stage 0 |
| 1 | 3 servers, 1 datacenter | 6 / 2 / 1 | 2 dead disks, or 1 server | the building |
| 1' | 3 servers in 3 datacenters | 2 / 2 / 1 | 1 server or 1 datacenter, or 2 dead disks | 2 servers |
| 2 | 3 datacenters × 2 servers | 2 / 1 / 1 | 1 datacenter, or any 2 servers | a datacenter and one more server at once |
| 3 | 3 datacenters × 3 servers | 2 / 1 / 1 | as stage 2, and a lost server rebuilds inside its datacenter | as stage 2 |
| 4 | 4 datacenters | 2 / 1 / 1, 3 of 4 | a datacenter lost for good, rebuilt with full margin | - |

### 2.17 table: healing needs room (fill limits for 1 and 2 dead disks)
(also in bullets in architecture.md)

  | Disks | Heals 1 dead disk at up to | Heals 2 at up to |
  |---|---|---|
  | 12 | 82 % | 75 % |
  | 17 (free bays filled) | 85 % | 79 % |

### 2.17 table: stage 0 local rebuild times (no network)
(also in bullets in architecture.md)

| Local, no network | To rebuild | Idle | Users active |
|---|---|---|---|
| a dead disk at 100 users (disks 24 % full) | 3.8 TB | 5 h | 9 h |
| a dead disk at 75 % | 12 TB | 15 h | 27 h |
| a dead disk at 85 % | 13.6 TB | 17 h | 31 h |
| a second dead disk meanwhile: the shared PGs back to 5 of 6 | 5.5-6.2 TB | 8-9 h | 14-16 h |
| the replacement disk, filled by backfill after burn-in | 12-13.6 TB | 17-19 h | |

### 2.17 table: stage 0 times over the link
(also in bullets in architecture.md)

| Over the link | Bytes | 1 Gbit/s | 10 Gbit/s |
|---|---|---|---|
| uploads (mode b), all users together | 1x in, 1.5x onto the disks | 125 MB/s | 1.25 GB/s; the disks' ~200 MB/s appends then decide |
| a third overlapping dead disk: the lost ~9 % of PGs from the copy | 9-10 TB | about a day | ~2 h, if the copy delivers |
| the server lost: full restore from the copy, at 100 users / 70 % / 85 % | 31 / 90 / 109 TB | 2.9 / 8.3 / 10 days | 7 h / 20 h / 1 day, if the copy delivers |
| the move to stage 1' (4 of 6 shards leave), at the 50 % background cap | 31 / 90 TB | 5.8 / 16.6 days | 14 / 40 h |

# R05 tables (lines 1576-2121 of the snapshot): every table verbatim, for the agents' reference

### 2.18 table: the start server (Dell T640)
(also in bullets in architecture.md)

| | |
|---|---|
| CPU, RAM | 2 × Xeon Silver 4108 (16 cores), 64 GB |
| Disks | 12 × 16 TB SATA HDD on "No RAID"; 18 bays, so 5-6 free |
| SSD | 240 GB enterprise SSD: boot, the Raft log, the disk indexes |
| Network | 10 Gbit/s with 100 TB of traffic a month |
| Console | iDRAC; remote reboot and reinstall included |
| Terms | cancelable monthly; delivered in 24 h |
| Capacity | 192 TB raw, 128 TB usable (4+2), 108.8 TB sellable at 85 % |

### 2.18 table: rebuild times by uplink
(also in bullets in architecture.md)

| Case | Lost | Moved | 1 Gbit/s | 2 Gbit/s | 10 Gbit/s |
|---|---|---|---|---|---|
| stage 1': a 16 TB disk of a 12 × 16 TB server | 13.6 TB | 41 TB | 7.6 days | 3.8 days | 18 h |
| stage 2/3: a 16 TB disk | 13.6 TB | 54 TB | 10 days | 5.0 days | 24 h |
| stage 1': a 24 TB disk | 20.4 TB | 61 TB | 11.3 days | 5.7 days | 27 h |
| stage 1': a lost 12 × 16 TB server (= its datacenter) | 163 TB | 326 TB | 60 days | 30 days | **6.0 days** |
| stage 1': a lost 17 × 16 TB server | 231 TB | 462 TB | 86 days | 43 days | 8.6 days |
| stage 2: a lost 12 × 16 TB server onto one replacement | 163 TB | 653 TB | 121 days | 60 days | 12 days |
| stage 3: a lost 12 × 24 TB server onto its 2 datacenter peers | 245 TB | 490 TB per peer | 91 days | 45 days | 9.1 days |

### 2.21 table: storage classes for few disks
(also in bullets in architecture.md)

| Disks | Class | Survives |
|---|---|---|
| 1 | `single` (1+0) | nothing: AzCtl says so and offers the off-site copy (2.17) |
| 2 | `mirror` (1+1) | one dead disk |
| 3-5 | `small` (2+1) | one dead disk |
| 6 or more | `standard` (4+2) | two dead disks |

### 2.22 table: classes by medium (class, medium, first byte, placement)
(also in bullets in architecture.md)

| Class | Medium | First-byte promise | Placement |
|---|---|---|---|
| `fast` | `ssd` | `instant` (within 1 s, est.) | by hash (2.10), over the SSDs |
| `standard` and the other disk classes of 2.10 | `hdd` | `instant` (within 1 s, est.) | by hash (2.10), over the HDDs |
| `archive` | `tape` | `minutes` (within 10 minutes, est.) | by catalogue: cartridge groups, bundles, two copies in two libraries; first on a rented tape service (a provider type; groups are key prefixes) |

### 2.22 table: `meta.db` tables and columns of the storage media
(also in bullets in architecture.md)

| Table | Content |
|---|---|
| `media_stats` | per device and hour: reads, bytes read, first-byte time (median, 99th percentile), sequential read and write MB/s (from transfers of 64 MiB or more), wait for the device (median, 99th percentile), busy share, read errors; for a tape drive also mounts, locates, back-hitches, bytes per mount. Hours kept 30 days, daily rows 2 years (est.) |
| `bottlenecks` | per account, class, direction and day: transfers, bytes, and the seconds in each stage (`queue`, `position`, `device`, `code`, `link`, `client`); no object key, no client address |
| `device_leases` | device, job, account, kind (`download`, `restore`, `mover`, `repair`), since, expires (renewed every 30 s, est.) |
| `tape_cartridges` | label, library, group, copy (0 or 1), capacity, bytes written, live bytes, state (`empty`, `filling`, `full`, `reclaiming`, `vaulted`, `retired`), mounts, day of the last full read |
| `tape_bundles` | bundle id, cartridge, position, length, bucket, BLAKE3; one row per copy |
| `objects` (new columns) | `last_read_day`, `reads` (stops at 255), `pin`, `bundle` (for an archived object); `class` exists (2.10) |

### 2.22 table: the stages of a transfer (what the bottleneck counters name)
(also in bullets in architecture.md)

| Stage | Counts the time | When it is the main stage |
|---|---|---|
| `queue` | waiting for a device lease or in the device's queue | more devices, or more drives per library |
| `position` | a disk seek; on tape the mount and the locate | data of the account is scattered, or the class is too slow for this use |
| `device` | reading or writing the medium | a faster medium helps |
| `code` | erasure coding and hashing | the node's CPU |
| `link` | the node's uplink or the path between nodes is full | more uplink; a faster medium does not help |
| `client` | the receiver reads slower than the node sends | nothing on the cluster's side; the mover does not promote |

### 2.22 table: the acceptance checks against the simulated tape drive
(also in bullets in architecture.md)

| Check | Passes when |
|---|---|
| `tape_roundtrip` | objects move from a disk class to the archive class (two copies) and back, byte for byte, with a crash injected at every step; an object is never without a complete copy |
| `tape_no_shoeshine` | a write run of 1 TiB and a restore over a 50 MB/s link end with 0 back-hitches; the same restore without the staging disk shows back-hitches |
| `tape_colocation` | after 50 accounts of different quotas are archived, each account's bundles lie in its group's cartridges only; a full restore of one account needs no more mounts than its cartridges plus one |
| `tape_parallel_restores` | two accounts in different groups restore at the same time on two drives; two requests for one cartridge share one mount in position order; a third job hears `retry_after` with a delay that proves true |
| `tape_lost_copy` | with one cartridge unreadable the restore reads the other copy, and the bundles are written again to a fresh cartridge |
| `tape_reclaim` | after 60 % of a cartridge's bytes are deleted the cartridge is rewritten, and its live bundles stay grouped by account |
| `tape_catalogue_rebuild` | the tape tables of `meta.db` are rebuilt from the bundle headers alone |
| `media_bottleneck_names_the_stage` | a slow client, a slow link, a busy drive and a far locate are each counted under their own stage |
| `ladder_is_a_hard_limit` | an account filled to its quota never holds more than a step's share in that step |
| `bulk_reads_use_free_disks` | two bulk reads on one server run on disjoint disks when k free shards exist for each |
| `archive_service_roundtrip` | the round trip of `tape_roundtrip` against an S3 test server that answers a read only after a restore delay; then the mover copies every bundle from the service to the simulated library and deletes it at the service |

### 2.22 table: the defaults of the media rules (all est.)
(also in bullets in architecture.md)

| Rule | Default |
|---|---|
| a transfer is measured for speed and bottleneck from | 64 MiB |
| a bulk job starts at | 1 GiB |
| a lease is renewed every | 30 s |
| run of one upload session in a volume | 64 MiB |
| a bucket gets volumes of its own on a disk when its expected bytes there reach | one volume (4 GiB); the expectation is 30 % of its quota share on that disk |
| a cartridge group is sized so that | 30 % of each account's archive share, summed, fills one cartridge; an account at half a cartridge or more is its own group |
| bundle size | 1 to 4 GiB |
| uplink of a site with a library | at least 10 Gbit/s, and at least 2.4 Gbit/s per LTO-9 half-height drive (300 MB/s) |
| a write run starts at | 100 GiB staged, or the oldest staged object 24 h old |
| requests are collected before a mount for | 60 s |
| a cartridge stays mounted after its last request for | 5 minutes |
| a turn of drive time | at least 15 minutes, ended at a bundle boundary |
| a restored object stays in the faster class at least | 7 days |
| an object moves at most once in | 7 days |
| reclamation below | 50 % live bytes |
| full read of every cartridge | once a year |
| a disk is `slow` | below half the median speed of its class for 7 days |
| `tape-shoeshine` | more than 1 back-hitch per 100 GiB, or fewer than 10 GiB per mount over a day |

### 3.1 table: the surface: what each machine listens on and never does
(also in bullets in architecture.md)

| Machine | Listens on | Never |
|---|---|---|
| storage node | the gated QUIC port (UDP); WireGuard (UDP: `wg0`, and `wg-kx` for the key exchange only, 3.6); admin and cluster ports **on `wg0` only** | any public TCP listener: no S3, no HTTPS, no TCP fallback, no `admin_from`/`peers4` TCP fallback (if the overlay is down, the provider console or rescue boot is the fallback) |
| company relay (optional, design open, 3.7) | TCP 443 inside the company | storage, keys, tokens, client addresses |
| `drive.azlin.io` (Fly.io, 6.11) | HTTPS: the wasm files and the first HTML page; the WebSocket bridge, whose QUIC packets go out over UDP only to nodes of signed maps | keys, tokens, plaintext, addresses on disk; an open proxy |
| payments | HTTPS (`pay.azlin.io`): return pages, card fields, webhooks | storage |
| `azlin.io` static page | static HTTPS (download the app, return after paying, open links in the app or in `drive.azlin.io`) | server logic |
| push relay | `azlin/1` (UDP) from nodes; HTTPS out to APNs and FCM | content |

### 3.3 table: where the packet dies, per core or queue (Cloudflare 2018 numbers)
(also in bullets in architecture.md)

| Where the packet dies | Per core or queue |
|---|---|
| delivered to a userspace socket and discarded | 175 kpps (333 kpps with conntrack off) |
| BPF socket filter | 512 kpps |
| iptables INPUT | 608 kpps |
| nftables ingress hook | 1.53 Mpps |
| iptables raw PREROUTING | 1.69 Mpps |
| tc ingress | 1.8 Mpps |
| **XDP** | **10.1 Mpps** |

### 3.4 table: the layers 0 to 6 of the DDoS floor
(also in bullets in architecture.md)

| Layer | What | Default |
|---|---|---|
| 0 | provider scrubber (a selection criterion of the provider type) | recommended |
| 1 | NIC: RSS, ring sizes, ntuple drops where available | on |
| 2 | **XDP** on the QUIC port (only PID 1 loads BPF programs; unprivileged BPF stays off): the gate, CID tags, per-source budgets for ungated packets, counters per reason | on |
| 3 | nftables netdev chain plus raw `notrack` for the QUIC port; drop, never reject; no ICMP echo to strangers; IPv6 ND from link-local only | on |
| 4 | QUIC: Retry when handshakes exceed a rate; a handshake cap | on |
| 5 | per-credential limits after authentication (D42); budgets for gated and relayed traffic key on the credential tag, never on a source IP | on |
| 6 | reaction: "under flood" mode tightens budgets and forces Retry; the watcher reports *flood, node fine*; AzCtl moves the seed role away from an attacked seed | on |

### 3.5 table: the old gist's ideas, judged
(also in bullets in architecture.md)

| Idea | Verdict |
|---|---|
| silent drop, "appears powered off" | yes: the gate |
| XDP drop at line rate | yes |
| a 16-byte MAC on every packet in 2 ns | not as written: first packet only, SipHash, tens of ns |
| the token server whitelists client IPs in an nftables set | no: breaks for mobile, CGNAT and migration, and the server would store client IPs |
| port hopping from a cluster secret | no: the secret would be every client's, uploads outlive a hop window, firewalls allow few ports |
| iroh in the kernel (`AF_IROH`) | no as written; WireGuard is the realistic version, used for admin and node-to-node; QUIC between nodes in userspace is the measured alternative (3.6, S35) |
| in-kernel QUIC at 10+ Gbit/s per core | not supported by evidence; a research item |
| an unprotected node survives a normal 1 Gbps DDoS | yes, after layers 1-4 |
| the server looks dead | yes: no TCP at all, and UDP only behind the gate |

### 3.6 table: the three traffic classes inside wg0
(also in bullets in architecture.md)

| Class | Carries | Connections | Priority |
|---|---|---|---|
| control | Raft (appends, votes, heartbeats), the event feed (5.13), leases | their own TCP connections per peer, `TCP_NODELAY` | first |
| rpc | forwards to the leader, registry reads, the other cluster RPCs | their own connections | second |
| bulk | repair, backfill, rebalance, re-encode, region streams | their own connections, `sendfile`, BBR, paced with `SO_MAX_PACING_RATE` to its budget (2.13) | last, within its cap |

### 3.7 table: provider research, outbound UDP for running Rust (13 rows) (summarized in architecture.md with a pointer; the table is not converted)

| Provider | Outbound UDP | Notes |
|---|---|---|
| Cloudflare Workers | **no**: `connect()` is TCP only and blocks port 25, Cloudflare's own ranges and private IPs (docs); UDP only as draft workerd PR #8140 behind an experimental flag | outbound WebSocket to any host works (docs); no WASI sockets; **workers-rs supports `#[event(email)]` since 0.8.4** (source), so no JavaScript entry is needed |
| Cloudflare Containers | **unclear, probably yes**: non-80/443 traffic goes straight to the internet when `enableInternet` is on; UDP never named | GA 2026-04-13; Workers Paid $5/mo; reached only through Worker -> Durable Object -> container; deploy by wrangler; a 5-minute test decides it |
| Cloudflare TURN | relays to public IPv4 for any client | a Worker cannot reach it: it sits on Cloudflare ranges that `connect()` blocks |
| Wasmer Edge | **yes through WASIX** (owner; Edge docs call TCP/UDP apps alpha / early access) | HTTP GA; custom domains by CNAME; WASIX registry has tokio/mio/socket2/ring forks but no quinn or rustls |
| Spin / Fermyon / Akamai Functions | **no in practice**: since Spin 4.1 incoming datagrams are dropped (`UdpReceive => false`, a likely bug); Akamai lists no sockets | Fermyon Cloud needs NS delegation and looks unmaintained |
| wasmCloud / Cosmonic | yes via wasi:sockets | no hosted sign-up; self-host only |
| Fastly, Deno Deploy (shutting down), Vercel, Netlify, Supabase | no or undocumented | |
| Fly.io Machines | **yes** | Machines API with the user's token, CNAME custom domains, ~$2-5/mo, no free tier; inbound QUIC not supported through UDP services |
| Google Cloud Run | **yes** (docs: egress is L4 TCP and UDP) | ingress HTTP only |
| AWS Lambda | yes (FAQ quote) | IAM is hard for non-technical users |
| Railway | yes (staff answer) | |
| a plain VM (Hetzner, DigitalOcean) | yes | the worst case, always works |
| iroh in wasm | relay-only over WebSocket | iroh relays forward only between iroh endpoints, so nodes would have to join as iroh endpoints |

### 3.8 table: which resource is congested when, and how it is throttled (also in bullets in architecture.md)

| Resource | Congested when | How |
|---|---|---|
| a node's link | above 80 % of the link (4.3) | the node computes the fair share by water-filling and paces only the accounts above it: their download sending rate and their upload flow-control credit |
| a disk | always fair, since any queue means contention | the disk actor's deficit round robin over accounts (2.15) |
| the metadata group's leader | its batches are full | batches filled round robin over accounts (2.4) |
| handshakes | above the handshake rate | Retry, then budgets per credential (3.4, layers 4-5) |

### 4.1 table: the eight databases (writer, contents, node token, if full or lost) (also in bullets in architecture.md)

| DB | Writer | Holds | Node token | If full or lost |
|---|---|---|---|---|
| `ctl` | AzCtl | nodes, sites, buckets, map keys and every signed map epoch, `node_config` (incl. `desired_release`), price ladders, link blocks, takedowns, bans, legal holds and operator-wide revocations (each signed with the operator key), issued join codes (token id, profile, datacenter, expiry, the provider's address) | RO | nodes serve from cache, where signed items never expire (2.4); backed up |
| `rel` | AzCtl | `release_blobs` (1 MiB rows), `images`, `image_sigs`, `image_approvals`, `approver_sets`, `hw_profiles` | RO | no update possible, nothing else stops; rebuilt from the signed tag (D59) |
| `ops` | AzCtl | `rollout_log`, `operator_keys`, operator inventory (IPMI addresses), assets, authority requests, reports, operator leases (bucket move, rekey) | none | backed up |
| `accounts` | payments | the drive side: pool, claims (D37), period tokens, issuer keys, archives (D58) | none | signups stop; backed up |
| `biz` | payments | the payer side: checkouts, refunds, provider objects, payment and webhook events, FX, vouchers, tax | none | the books; backed up |
| `fleet` | nodes, own signed rows | join requests, disk states, burn-in records, node inventory, quota usage, frozen buckets, node leases | RW own rows | joins and quota freezes stall; reconstructible |
| `tele` | nodes (signed rows), the watcher and the health prober | heartbeats (`node_status`), events, disk health, stats and rollups, `node_stats`, service status, canary runs, flood counters, pages, alerts, capacity forecasts (4.3), CT state | RW own rows | droppable; the watcher pages on missing heartbeats |
| `bulk` | nodes | logs, boot records, crash rings, event archives, cold bundle bodies | RW own rows | droppable; nodes keep a ring |

### 4.1 table: tokens per database and per party (also in bullets in architecture.md)

| | `ctl` | `rel` | `ops` | `accounts` | `biz` | `fleet` | `tele` | `bulk` |
|---|---|---|---|---|---|---|---|---|
| node | RO | RO | - | - | - | RW own | RW own | RW own |
| watcher (leader) | RO | - | - | - | - | RW own (quota usage) | RW own (pages, capacity) | - |
| health prober | RO (the map, push registrations) | - | - | - | - | - | RO pages, RW own rows | - |
| payments | - | - | - | RW | RW | - | - | - |
| AzCtl | RW | RW | RW | RO | RO | RO | RO | RO |
| new server, before approval | - | - | - | - | - | RW, through the `fleet` token in its `node.json`: adds its join request, reads its answer | - | - |

### 4.1 table: flows across databases (source of truth, steps, repeat safety, who resumes) (also in bullets in architecture.md)

| Flow | Source of truth | Steps | What makes a repeat harmless | Who resumes it |
|---|---|---|---|---|
| a payment: signup, upgrade, renewal | the provider's event | `biz` (the payment) -> `accounts` (claim, period) -> an entitlement signed with the payments key -> the account's metadata group | the provider's event id; the entitlement's version (the higher wins) | the payments service, on the next webhook or its poll of the provider |
| a refund or chargeback | the provider's event | `biz` -> `accounts` (the period shortened) -> a new entitlement | the provider's event id; the entitlement's version | as a payment |
| a period ends unpaid, a downgrade | the period in `accounts` | an entitlement for the lower plan -> the metadata group sets read-only (6.10 V7) | the entitlement's version | the payments service's daily pass |
| a node joins | the join request in `fleet` | approval signed in AzCtl -> `ctl` (node row, new map epoch) -> tokens sealed to the node in the endpoints document -> the node adopts them | the join-code hash; the map epoch | AzCtl at the next approve; the node keeps polling |
| quota use | the metadata group | the leader writes a bucket's usage to `fleet` when it changes, at most once an hour, because Turso caps the rows written per month (every minute would be ~43 million rows a month at 1,000 accounts) | the hour in the row's key | the next hour; the rows are a copy |
| a database moves or its tokens rotate | AzCtl's signed endpoints document | the steps above | the document's epoch | AzCtl; nodes pass the document on |

### 4.3 table: the columns of the node_stats row (source and why) (also in bullets in architecture.md)

| Column | Source | Why |
|---|---|---|
| link speed; rx and tx bytes; the busiest second (rx, tx); drops | `/proc/net/dev`, the XDP counters | network headroom |
| active clients | the endpoint's connection count | the real load measure |
| `conn_mem` (connection buffers against their budget, memory per connection); `udp_rcvbuf_drops` | noq's counters; `/proc/net/snmp` `Udp: RcvbufErrors` | the connection cap and budget of 2.5 in production; a socket queue too small (2.8) |
| `cpu_busy` (average and busiest second), `cpu_hot_core`, `cpu_softirq`, `cpu_iowait` | `/proc/stat` | CPU-bound? one hot QUIC core? floods? |
| `cpu_pressure` | `/proc/pressure/cpu` some avg60 | work waiting for CPU |
| `disk_busy` per disk, max of the minute | `/proc/diskstats` | HDD saturation, the usual first limit |
| `roles` | the map | storage, seed |

### 4.3 table: what is forecast and each threshold (also in bullets in architecture.md)

| Resource | Threshold |
|---|---|
| stored bytes per storage class | the fill rule: 70 % (fill the free bays, or order), 75 % (never past) (2.18) |
| sold quota | the sell limit (the capacity gate) |
| peak-hour network p95, busiest-hour CPU, disk busy | 60 %, 70 %, 80 % (the alerts above) |
| a metadata group's peak requests | a third of its measured capacity (2.4) |
| the voters' SSDs (Raft log, snapshots, indexes) | 70 % |
| `watch` connections per node | 70 % of the limit (2.5) |
| the off-site copy's space | 80 % |
| each control database's size, and the rows written this month | 70 % of the provider's limits |

# R07 tables (sections 5 to 5.10): every table of the range, verbatim from the snapshot, lines 2530-2995

### 5.2 table: entities (also in bullets in architecture.md, without the Today column)

| Entity | What it is | Today |
|---|---|---|
| Account | billing and admin unit: `personal`, `family`, `team`, `business` | a drive |
| Member | a person or an app principal (`kind`), with a member key | a member of a drive |
| Device | one installation with its own keys | a device key |
| Group | a set of members; groups nest (departments) | none |
| Space | key scope, membership scope and sync root: prefix `s/<space>/` of a bucket | an encrypted drive |
| Grant | a member's or group's role on a space, possibly a member of another account | a share grant |
| Log entry | a signed change to the account: members, devices, roles, groups, policies, delegations | none |
| Chain entry | a signed change to one space's membership | none |
| Link | a public read capability on chosen objects | presigned URL + AZS1 manifest |
| Request | a public write-only capability into a space: file requests, mail ingress, notices | drops (mail) |
| Lock | a retention or legal hold | retention only (D38, D58) |

### 5.2 table: where state lives (also in bullets in architecture.md)

| State | Lives in | Written by | Server reads it? |
|---|---|---|---|
| file names, folders, versions, chunk index, display names | space repository, in the bucket | devices | no (sealed) |
| file contents, previews, derived records | packs, in the bucket | devices | no (sealed) |
| all key wraps (member, group, space epochs, escrow) | `reg_wrap` in the registry | devices | stores opaque envelopes |
| who may do what: accounts, members, devices, groups, grants, policy | registry (`meta.db`) | replay of signed log and chain entries and entitlements | yes: it enforces it |
| links, requests, locks, revocations | registry | devices, admins, operator holds | yes |
| objects, versions, retention, CAS heads, append logs | `meta.db` | nodes | object level only |
| price ladders, takedowns, legal holds from authority requests | `ctl` | AzCtl | yes |

### 5.3 table: `reg_account` columns (also in bullets in architecture.md)

| Column | Meaning |
|---|---|
| `account_id` | contract 4 aliases today's `DriveId` |
| `kind` | personal, family, team, business |
| `meta_group` | which metadata group holds it (one today) |
| `region` | data residency; null = cluster default |
| `state` | writable, read-only, locked, deleting (the 14-day cool-off, 5.17), archived |
| `ban_until` | an operator ban (abuse, a court order): refresh refuses until then; set with `azctl account ban` |
| `links_disabled` | public (`anyone`) links paused after reports from five devices in 30 days (3.9), until the operator switches them back on |
| `opaque_setup` | the account's own OPAQUE server setup (its OPRF seed and key pair), sealed to the voters like the credential key; it moves with the account and is in every snapshot (5.12) |
| `entitlement` | the latest entitlement, signed by the payments key |
| `quota_bytes`, `seats` | from the entitlement |
| `policy`, `policy_epoch` | the account policy (5.10); a new epoch invalidates credentials |
| `genesis_hash` | hash of the log's first entry: the account's pin (8.4) |
| `audit_pub`, `escrow_pub` | the team's audit and escrow public keys |
| `min_client` | a workspace minimum app version on top of the global one (`client_too_old`) |

### 5.3 table: `reg_device` columns (also in bullets in architecture.md)

| Column | Meaning |
|---|---|
| `device_id`, `account_id`, `member_id` | ids |
| `key_suite`, `kem_pub`, `sig_pub` | the device's public keys of suite 3, classical and post-quantum together (software keys wrapped by a hardware P-256 key, 7.4) |
| `hardware_key` | the public half of a second signing key in a security chip, with its kind and its chip; empty without one |
| `state` | pending (it waits), active, revoked |
| `enrolled_by` | own device, admins, the paper code, contacts, escrow |
| `hold_until` | exact time at which the device counts (7.5) |
| `evidence` | device evidence kind: MDM certificate tied to the inventory |
| `label_sealed` | the device name, sealed to the member |
| `push_sealed` | push token sealed to the push relay's key |
| `p2p_id` | iroh id for LAN sync and calls |
| `wipe_requested_at` | when the signed entry that erases it came in (5.9) |
| `last_seen` | day start |

### 5.4 table: `reg_space` columns (also in bullets in architecture.md)

| Column | Meaning |
|---|---|
| `space_id`, `account_id`, `bucket`, `prefix` | `s/<space_id>/` of the account's bucket for its region |
| `kind` | `root`, `shared`, `team`, `private_member` (family), `inbox`, `conversation`, `system_audit` |
| `key_epoch` | current space key epoch |
| `history` | `full` (joiners get the epoch chain) or `forward` (rotate on add, no chain for joiners) |
| `retention_days`, `count_retained` | from entitlement and policy (D38, D58) |
| `lock_mode`, `lock_days`, `legal_hold` | none, governance or compliance (5.8) |
| `region`, `quota_soft` | overrides |
| `class` | the storage class of new writes (2.10) |
| `replicas`, `replication` | replica regions; `async` or `sync` (2.10) |
| `created_by`, `chain_head`, `archived_at` | bookkeeping; the head of the space's membership chain |

### 5.5 table: envelope v2 fields (also in bullets in architecture.md)

  | Field | Meaning |
  |---|---|
  | `v` | 2 |
  | `alg` | 1 X25519 sealed box; 2 X25519 + ML-KEM-768 hybrid; 3 Argon2id passphrase; 4 PRF; 5 Shamir share; 6 sealed to an attested key (`evidence`, `policy`); 7 threshold escrow |
  | `rcpt` | BLAKE3 of the recipient's public key |
  | `epk`, `kem_ct` | ephemeral X25519 key; ML-KEM ciphertext |
  | `nonce`, `ct` | XChaCha20-Poly1305 |
  | `ctx` | what is wrapped (`space/<id>/epoch/<n>`); also the associated data |
  | `signer`, `sig` | the wrapping device and its signature |

### 5.7 table: pointer v2 fields (also in bullets in architecture.md)

| Field |
|---|
| `v`, `size`, `mtime`, `mode`, `blake3` of the original |
| `transform` and its parameters |
| `chunks`: `(full hash, raw length, pack, offset, stored length)`, or a chunk-list object for huge files |
| `author_device`; no signature, the signed entry of the space's log lists the version (5.9) |
| `previews` `(kind, w, h, chunk refs)` |
| `streams` (HLS-style renditions), `xattrs`, `labels` |
| `derived`: `(extractor, model_id, model_version, record ref)` |
| `created_at` |

### 5.9 table: team log entry fields (also in bullets in architecture.md)

| Field | Meaning |
|---|---|
| `v`, `account`, `seq`, `prev`, `at` | the chain |
| `signer` | a device, a key named by `delegate`, the payments service's key, or a way back of a member (7.5) |
| `op`, `args` | the change; `args` is server-readable |
| `sealed` | display data (names, emails), encrypted under the account's seal key, which only members hold (`reg_wrap` kind `seal`; deleting it shreds them, 5.17) |
| `cosigners` | further signatures, for a quorum or for a new set of ways back |
| `passkeys` | passkey assertions with user verification over the entry hash |
| `signatures` | Ed25519 and ML-DSA-87 together (suite 3) |

### 5.9 table: team log ops and who may sign (also in bullets in architecture.md)

| Op | Who may sign | A person at the keyboard |
|---|---|---|
| `genesis` | the first owner device | if there is a passkey |
| `device_add` | the member's own device; others by the order of 7.5 | if there is one; others by that order |
| `device_remove` (one, all but one, all of a person) | the member's own device; whoever stands higher (7.5) | never; erasing the device: a person or a day |
| `device_refuse` | the member's own device, an admin | never |
| `member_join` | the invitee | if there is a passkey |
| `member_invite`, `member_managed` | admin, in its scope | never; an invitation as admin: a person or a day |
| `member_role`, `member_suspend`, `member_remove` | admin, in its scope; for an owner only another owner | taking away: never. Giving, and taking out an admin: a person or a day. Another owner: a person and 48 hours, and he can stop it |
| `member_rekey` | the member's own device | never |
| `group_rekey` | admin or group admin in scope | never |
| `group_create`, `group_member`, `group_move` | admin or group admin in scope | never |
| `passkeys_set` | the member's own device | taking one out: never; a new one: a person or a day |
| `recovery_set` | the member's own device; who signs beside it decides the wait (7.5) | by that order |
| `policy_set` | admin, with the policy's quorum | stricter: never; looser: a person or a day |
| `escrow_set`, `admin_quorum_set` | admin, with the policy's quorum | a person or a day |
| `audit_key_set` | admin, with the policy's quorum | never |
| `escrow_open` | quorum (7.6) | a person and the wait of the policy |
| `delegate` | admin: names a key and the exact ops it may sign (e.g. the identity service: `member_suspend`, pending members; the key agent: its approvals) | a person or a day |
| `account_delete` | the quorum of the admins | a person each, and 14 days |
| `stop` | for a device or a set of ways: whoever stands higher (7.5). For `account_delete`: one owner, one admin or the paper code. For the removal of an owner: he himself. Otherwise: a device of the signer, an admin | never |
| `entitlement` | replayed from the payments service's submission | never |
| `app:<name>/...` | as the app's own rules say; **stored and served, never interpreted** by storage | never |

### 5.9 table: the orders of a space's member list and who may sign

| Order | Who may sign | A person at the keyboard |
|---|---|---|
| `space_create` | by the creation rules (5.4) | never |
| `space_grant` | manager; an admin only for a space without a manager | never; as manager, to another account, or an app that may clear a folder: a person or a day |
| `space_revoke` | manager; the grantee; an owner or admin | never |
| `space_rekey` | manager, or an app with that permission | never |
| `space_history` | manager | never |
| `keep_set` | manager | longer: never; shorter, and every compliance rule: a person and 48 hours |
| `request_set`, `request_end` | manager | never |
| `log_end_add` | manager | never |
| `stop` | any manager, any device of the signer | never |

### 5.10 table: account policy fields and defaults (also in bullets in architecture.md)

| Field | personal / family / team / business default |
|---|---|
| `credential_ttl_s` | 12 h / 12 h / 12 h / 1 h |
| `device_approval` | self or quorum / self or quorum / self or quorum / self or quorum |
| `max_devices_per_member` | 10 |
| `managed_default` | no / no (private spaces never) / no / yes |
| `sso_required`, `sso_max_age_s` | no / no / optional / optional; a max age keeps sessions through identity-service outages |
| `escrow_open_wait_s` | 72 h for an active member |
| `audit_level` | none / none / admin / access summary (none, admin, access_summary, access_full) |
| `admin_quorum` | 1 for personal and family; business: 2 for admin changes, policy, escrow, escrow_open, quorum enrollments |
| `link_policy` | the audiences allowed, the maximum expiry, a password required for `anyone`, forced `preview_only`, forced watermark, `app_only` forced, whether uploads, edit, comments, open logs and slugs are allowed (5.12); `makers`: readers / readers / editors / editors |
| `request_policy` | allowed, maximum expiry, maximum files and bytes |
| `browser_devices` | allowed / allowed / allowed / allowed; a business may forbid AzDrive in the browser (6.11) |
| `external_sharing` | allowed / allowed / allowed / same workspace only |
| `allowed_networks` | later: an allow-list checked in RAM, never stored |
| `updates` | auto / ... / `managed_by_mdm` |
| `min_client` | the smallest version that may write; 0.0.0, which is every version, until an admin sets one |

### 5.10 table: the smallest and the largest value of each rule

| Rule | Smallest | Largest |
|---|---|---|
| `credential_ttl_s` | 15 minutes | 12 hours |
| `escrow_open_wait_s` | 24 hours | 14 days |
| `sso_max_age_s` | 1 hour | 90 days, or none |
| `sso_required` | does not apply to owners | - |
| `max_devices_per_member` | 2 | 50; it counts only when a device comes in |
| `admin_quorum` | 1 | 8; what counts is at most the number of admins besides the one it is about |
| `min_client` | - | the version of the device that signs the rule |
| `link_policy` maximum expiry, `request_policy` maximum expiry | 1 day | none |
| `request_policy` maximum files, maximum bytes | 1 file, 1 MB | none |
| the other fields | they close a door for something new, and nobody loses a device or a grant by them | - |

# R08 tables: sections 5.11 to 5.17 (verbatim from the snapshot, lines 2996-3415)

### 5.11 table: credential v2 fields
(also in bullets in architecture.md)

  | Field | Meaning |
  |---|---|
  | `account`, `member`, `device` | who |
  | `holder` | who may use it: the id of the signing key of the device or app, or "whoever has it" for a link or a request |
  | `hardware` | the device's key in a security chip, when it has one; the credential is refused without its signature |
  | `policy_epoch` | a policy change invalidates older credentials |
  | `scopes` | **only narrows**: for links, requests, app principals, CI. A device credential has none; nodes check grants in the registry |
  | `issued_at`, `expires_at`, `key_epoch`, `nonce` | as today |
  | `place` | how far the team log had come when it was given out |
  | `sso` | identity provider and auth time |

### 5.12 table: link options (group, option, values, strength)
(also in bullets in architecture.md)

| Group | Option | Values | Strength |
|---|---|---|---|
| who | `audience` | `anyone` with the link; `signed_in` (any Azlin account); `members` (this account, or chosen groups); `people` (named people: the share key is wrapped to each one's member key, so a forwarded URL opens nothing); `approval` (anyone may ask, and a device of the sharer approves) | key for `anyone`, `people` and `approval`; server for `signed_in` and `members` |
| | `password` | with any audience; checked with OPAQUE (below) | key and server |
| | `app_only` | the link does not open in `drive.azlin.io` | app |
| what | `kind` | `file`, `selection` (hand-picked files), `folder_snapshot`, `folder_live` (follows edits), `version` (one pinned version) | key: the manifest holds keys only for what is shared, and no other file's name |
| | `subfolders` | with or without | key |
| when | `not_before`, `expires_at` | dates | server |
| | `expires_after_open` | a duration from the first open | server |
| | `idle_expiry` | days without an open | server |
| | `one_time` | the first complete download revokes it | server |
| how much | `max_downloads`, `bytes_cap` | counts, bytes | server |
| | `max_devices` | distinct devices or browsers, counted by a random token each keeps (never an address) | server |
| rights | `download` or `preview_only` | preview only: no save, export, print or copy; screenshots blocked where the platform allows (Android) | app |
| | `allow_upload` | recipients add files through a paired request (Requests, below); the space's devices adopt them into the shared folder | key and server |
| | `edit` | named audiences only: the recipient becomes an external member with write access (a `reg_grant`) once a device of the sharer confirms | key and server |
| | `comment` | signed-in audiences: recipients append to the link's comment log (an append log, 5.13) | server |
| | `allow_reshare` | whether the apps offer to share it on | app |
| | `watermark` | previews carry the viewer's account name, or "link `<id>` · date" for an anonymous viewer | app |
| telling the sharer | `notify` | never, the first open, every open; delivered as `link_used` (5.13) | server |
| | `open_log` | signed-in audiences only, off by default: which account or member opened it and when; the recipient is told before opening (M7) | server |
| presentation | `title`, `message` | sealed under the link key, so only recipients read them | key |
| | `slug` | a readable name instead of the random id; only with a password or a named audience, because a name can be guessed | server |

### 5.13 table: events and their payloads
(also in bullets in architecture.md)

| Event | Payload |
|---|---|
| `head_changed` | space, version |
| `log_appended` | team log: op, subject; space chain: space |
| `revoked` | device or member |
| `key_epoch` | space or group, epoch |
| `policy_changed` | policy epoch |
| `inbox_item` | request, count |
| `objects_written` | object keys before the commit (others prefetch) |
| `peer_online` | device, iroh id (LAN sync) |
| `link_used` | link, downloads |
| `key_arrived` | account or space |
| `key_awaited` | account or space |

### 5.13 table: `watch` levels (level, when, delivery)
(also in bullets in architecture.md)

  | Level | When | Delivery |
  |---|---|---|
  | `live` | the space is open on screen: a folder in view, an open chat | every change at once |
  | `sync` | the space is synced on this device | at most one event per space per 5 s **est.** |
  | `notify` | a member, but not synced: a muted chat, a team space not on this device | only notices: `inbox_item`, and `log_appended` entries addressed to the member |
  | none | everything else | nothing |

### 5.13 table: the two kinds of push (kind, for, APNs / FCM, the app)
(also in bullets in architecture.md)

  | Kind | For | APNs / FCM | The app |
  |---|---|---|---|
  | `alert` | a message or mail to the member, a mention, an invitation, a security notice | a visible notification marked mutable (APNs) or high priority (FCM), saying only "New activity" | a notification extension wakes, fetches the item over `azlin/1`, decrypts it on the device and shows the real text (as AzCtl's alerts, 4.1) |
  | `background` | a synced space changed | a background push (APNs) or normal priority (FCM) | syncs when the system grants it time |

### 5.15 table: what each party sees and the target (what, who sees it, target)
(also in bullets in architecture.md)

| What | Who sees it | Target |
|---|---|---|
| a client's IP while connected | nodes, company relays | never stored (R1-R3) |
| payer <-> account | payments | blind tokens (D37); the payer's IP reaches `pay.azlin.io` during checkout and is never stored (R1); a later option is OHTTP for the checkout requests |
| account <-> IP | nodes | never stored; VPN and MASQUE for those who want it hidden (M2) |
| two accounts on one device | nodes | separate connections, keys and tickets per account (M3) |
| file sizes, counts, timing | nodes | packs padded to buckets (M4), commits debounced (M5) |
| who shares with whom | the registry | pseudonymous ids; capability grants where an account wants to hide even that (M6) |
| who opens a link | link serving | counters only; an open log only for a signed-in audience when the sharer turned it on and the recipient was told (M7) |
| when a device is notified | APNs/FCM | content-free payloads, tokens sealed to the relay (M9) |
| which spaces a device has open on screen | its home node | the `watch` level `live` says so, updated as screens change (5.13); RAM only |
| the others' IP addresses in a direct call | every participant | stated in the product; AzMeet says so before a public call with strangers (6.4) |

### 5.15 table: who else sees what: the processor list (party, what it sees, for whom, where and basis)
(also in bullets in architecture.md)

| Party | What it sees | For whom | Where, basis |
|---|---|---|---|
| storage providers | ciphertext on disks, traffic | every account | EU |
| Hetzner Storage Box | ciphertext of the off-site copy | every account | EU |
| Turso Cloud | control data: nodes, prices, `accounts`, `biz` (payer data) | every account | an EU region (check) |
| Fly.io | the browser users' IP addresses at `drive.azlin.io`'s bridge, and the static `mail.azlin.io` | browser users | EU regions; a data-processing agreement with Fly |
| payment providers (Stripe, GoCardless; Apple and Google for store purchases) | payer data | payers | their own controllership plus agreements |
| Apple and Google push | sealed push tokens, the timing of pushes | phones, including self-hosted clusters' (Azlin's push relay) | the relay stores and logs nothing |
| Cloudflare | everything a customer's own Workers handle | that customer | the customer's own account and processor, not Azlin's |

# R09 tables (6.1 to 6.8), verbatim from the snapshot

### 6.1 table: where each app's data lives (App, Data, Where) (also in bullets in architecture.md)

| App | Data | Where |
|---|---|---|
| Mail | messages `.eml`, folders, read/flag/label markers | files in the mail space (exists), markers in its append log |
| | an incoming message before a device files it | an AZD2 drop through the mailbox's request |
| | domains, recipient routes, aliases, lists, per-mailbox request ids | the ingress's own store (the Worker's database on the user's account, or Stalwart's config) |
| | spam verdicts, SPF/DKIM/DMARC results | headers inside the sealed drop |
| | IMAP UIDs | AzMail's bridge's local state (exists) |
| Calendar | events, calendars | files (exists) |
| | free/busy for others | a separate availability space behind a link or grant (a grant on the calendar space would hand over its key) |
| | invitations to outsiders | iMIP through the sending relay (6.3) |
| Contacts, notes, tasks | cards, notes, tasks | files (exists) |
| Meet | rooms: id, code, access rule, schedule (org mode only) | the meet service's database (6.9) |
| | call tickets, presence | the meet service's database, with a TTL |
| | media | peer to peer, never stored |
| | recording, transcript, summary | files in the team's meetings space, written by the owner's device |
| Chat | conversations | one space each, kind `conversation` |
| | messages | the conversation's append log, sealed under the space key, signed per record |
| | typing, read receipts, presence | peer to peer |

### 6.2 table: the four adapters (what each wraps and where it runs) (also in bullets in architecture.md)

  | Adapter | Wraps | Runs on |
  |---|---|---|
  | `worker` | workers-rs: fetch, scheduled and **email** handlers (`#[event(email)]` since worker 0.8.4, so no JavaScript entry), D1, KV | Cloudflare (the user's account, or Azlin's for the public meet) |
  | `native` | tokio, hyper/axum, SQLite or libsql, noq | a VM or server over SSH, on-premises, Azlin's machines |
  | `wasix` | the native adapter built for WASIX | Wasmer Edge: the wasm target where UDP is needed |
  | `component` | `wasi:http`, `wasi:sockets` (WASI 0.3) | wasmCloud, Wasmtime (kept, not planned for deployment) |

### 6.2 table: which service runs on which adapter, and who runs it (also in bullets in architecture.md)

| Service | `worker` | `native` | Run by |
|---|---|---|---|
| meet service | yes (D1) | yes | Azlin (public, `meet.azlin.io`); customer (org mode) |
| mail ingress | no | `azlin-deliver` next to Stalwart | customer |
| mail sending relay | yes (Cloudflare Email Service, the default) | Stalwart submission, or a typed SMTP relay provider | customer |
| short-link service (8.7) | yes | yes | customer |
| identity service | yes | yes | customer |
| key agent | **no**: a Worker secret is readable by anyone who can deploy to the account | yes | customer |
| directory sync agent (LDAP) | no | yes, inside the company network | customer |
| company relay (3.7, OPEN) | no (no UDP) | yes | companies |
| payments | no (native only, storage layer) | yes | Azlin |
| `drive.azlin.io`: page and bridge (6.11) | no (the bridge needs UDP) | yes (Fly.io) | Azlin |

### 6.3 table: the inbound ingress type the customer owns, and none (also in bullets in architecture.md)

| Type | What the customer has | What runs |
|---|---|---|
| `stalwart` | one or two servers, e.g. Fly.io machines or VMs (public IPv4, port 25 open), SSH or API access | upstream Stalwart Community (AGPL-3.0, unmodified) as MX, plus `azlin-deliver` |
| none | | AzMail only: no mail on this domain; AzMail can still use existing IMAP accounts |

### 6.3 table: what OpenPGP adds on top of the sealing, with and without it (also in bullets in architecture.md)

| | Without OpenPGP | With OpenPGP |
|---|---|---|
| inbound from an ordinary sender (Gmail, Outlook) | the ingress sees the plaintext in RAM, then seals it (AZD2) | the same: OpenPGP cannot help when the sender doesn't use it |
| inbound from a sender who encrypts to our key | (not possible) | the ingress, Cloudflare and Stalwart see only ciphertext; only the member's devices can read the body |
| outbound to a recipient with a key | the relay and the recipient's server see the plaintext | AzMail encrypts on the device before the relay; only the recipient reads it |
| proof of who sent it | DKIM: "this passed through example.com's server" | plus a signature by the person's own key: "Alice wrote this", checkable by any OpenPGP client |

### 6.4 table: the two meet modes, public and org (also in bullets in architecture.md)

| Mode | Where | Who gets a room's participants |
|---|---|---|
| **public** | `meet.azlin.io`, AzWorkspace's default (owner) | anyone with the link, no login, like meet.google.com or zoom.us; a short code lets someone knock and a member admits them |
| **org** | `meet.<domain>`, installed by AzWorkspace as a Worker on the user's Cloudflare (D1) or on their server | whoever the rules allow |

### 6.4 table: org mode access control, question by question (also in bullets in architecture.md)

| Question | How |
|---|---|
| Is this device in the company? | it presents a **member assertion** (5.11); the service checks it against the cluster anchors and the account id set at install |
| May it create rooms? | the install's rule: every member, or chosen groups (from the assertion's groups) |
| May it join this room? | the room's rule, chosen when the meeting is scheduled: anyone with the link; members only; chosen groups; members plus guests |
| Is a participant external? | no assertion for this account = external |
| Who admits a guest? | knocking, a member admits (exists) |

### 6.7 table: the on-device extractors, their output and size (also in bullets in architecture.md)

| Extractor (models chosen at build time, licence checked) | Output | Size |
|---|---|---|
| image embedding (CLIP/SigLIP family; a mobile variant) | 512-768 dims, int8 | ~0.5-1 KB |
| caption (small vision-language model) | one or two sentences | ~200 B |
| OCR and document text | text with positions | 0-50 KB |
| labels, EXIF, place (offline reverse geocoding) | ids, date, camera, city | ~100-300 B |
| faces (opt-in) | boxes, embeddings, clusters; names only from the user | ~1 KB per face |
| audio and video | transcript, key-frame embeddings | variable |

# R10 tables.md: every table of lines 3838-4265 (sections 6.9 and 6.10), verbatim from the frozen snapshot

### 6.9 table: Meet service, every column of config, room, peer, knock and nonce (summarized in bullets in architecture.md; every column is here)

| Table | Column | Meaning |
|---|---|---|
| `config` (one row) | `mode` | `public` or `org` |
| | `account_id` | org mode: the workspace's account; null in public mode |
| | `anchors` | org mode: the storage cluster's map-key anchors, to verify member assertions |
| | `create_rule` | org mode: `members` or a list of group ids |
| | `default_join_rule` | org mode: `link`, `members`, `groups`, `members_and_guests` |
| | `updated_at`, `updated_by` | the admin member who last changed it, checked by a member assertion with role admin |
| `room` | `room_id` (PK) | random |
| | `code` (unique) | a short knock code |
| | `invite_pub` | the room's public key; knock and admission proofs are checked against it |
| | `kind` | `once` or `recurring` |
| | `join_rule`, `groups` | org mode only: the room's rule and group ids |
| | `host_members` | org mode only: member ids allowed to admit and end |
| | `starts_at`, `ends_at` | org mode only; public mode stores no schedule |
| | `secret_epoch` | bumped when a recurring room's link secret rotates (a host's offboarding) |
| | `created_at`, `expires_at` | public rooms expire after inactivity |
| `peer` | `room_id`, `room_device_pub` (PK) | the participant's per-room device key, so devices are not linkable across rooms |
| | `ticket` | the iroh node id only; candidate addresses pass through the service's memory and are **never stored** (6.4) |
| | `internal` | org mode: a member assertion for this account was checked; advisory for clients |
| | `sig` | the participant's signature over room, key, ticket |
| | `updated_at`, `expires_at` | heartbeat; gone a minute after the last one |
| `knock` | `room_id`, `room_device_pub` (PK) | someone waiting at the door |
| | `name_sealed` | the name they typed, sealed to `invite_pub` |
| | `admission` | a host's signature letting them in, or null |
| | `created_at`, `expires_at` | minutes |
| `nonce` | `nonce` (PK), `expires_at` | replay protection for admin requests |

### 6.9 table: Mail service, every column of config, domain, mailbox, address, send_as, counter and nonce (summarized in bullets in architecture.md; every column is here)

| Table | Column | Meaning |
|---|---|---|
| `config` (one row) | `account_id`, `anchors` | the workspace and its storage cluster |
| | `writer_key_ref` | where the ingress's Ed25519 signing key lives: a Worker secret, or a file on the server; its public half is `writer_pub` in every mailbox request |
| | `relay_kind` | the sending relay: `cloudflare_email_service`, `stalwart` or `smtp_provider` (a typed provider) |
| | `send_limits` | per-member sends per hour and per day, and the burst that holds sending for an admin (6.3) |
| | `journal_pub` | optional compliance key: a sealed copy of every message in and out |
| | `updated_at`, `updated_by` | an admin member, checked by assertion |
| `domain` | `domain` (PK) | `example.com` |
| | `state` | `pending_dns`, `active`, `removed` |
| | `dkim_selector`, `dkim_state` | the relay's current selector; the key itself stays in the relay (Cloudflare or Stalwart) |
| | `added_at` | |
| `mailbox` | `mailbox_id` (PK) | |
| | `kind` | `personal`, `shared` (`support@`), `list` (`team@`) |
| | `space_id` | the mail space in storage |
| | `request_id` | the upload-only capability into that space: the secret only this service and storage know |
| | `request_pub` | the key every message is sealed to |
| | `state` | `active`, `forwarding`, `autoreply`, `rejecting` (after an offboarding) |
| | `forward_to` | a mailbox id, for `forwarding` |
| | `autoreply_text` | readable by the service, which must send it; the admin sees this when setting it |
| | `created_at`, `updated_at` | |
| `address` | `address` (PK) | `alice@example.com`, `a@example.com`, `support@example.com` |
| | `mailbox_id` | where it delivers |
| | `kind` | `primary`, `alias` |
| `send_as` | `member_id`, `address` (PK) | which From addresses a member may use; the relay checks it against the member assertion |
| | `kind` | `own`, `delegate` (send on behalf: the `Sender` header names the assistant) |
| `counter` | `day`, `mailbox_id`, `received`, `rejected`, `spam`, `sent` | counts only, no message metadata |
| `nonce` | `nonce` (PK), `expires_at` | replay protection for admin and sending requests |

### 6.9 table: Identity service, every column of config, idp, subject, scim_token, scim_user, scim_group, scim_membership, proposal, sync_agent and login (summarized in bullets in architecture.md; every column is here)

| Table | Column | Meaning |
|---|---|---|
| `config` (one row) | `account_id`, `anchors` | |
| | `attest_key_ref` | its signing key; the public half is in the team log's `delegate` entry |
| | `delegate_seq` | that entry's sequence number |
| | `admins_pub` | the keys proposals are sealed to |
| | `sso_max_age_s` | copied from policy |
| `idp` | `idp_id` (PK) | |
| | `kind` | `oidc`, `saml` |
| | `issuer`, `client_id` | |
| | `auth_method` | `private_key_jwt` (preferred) or `client_secret` |
| | `client_key_ref` | where the key or secret lives |
| | `metadata` | the OIDC discovery document or SAML metadata, cached |
| | `metadata_at` | when it was fetched |
| | `state` | `active`, `disabled` |
| `subject` | `idp_id`, `subject_hash` (PK) | `HMAC(service key, issuer || sub)`, so a leaked database names nobody |
| | `member_id` | the linked member, or null while pending |
| | `state` | `pending`, `linked`, `suspended` |
| | `first_day`, `last_auth_day` | day starts |
| `scim_token` | `token_id` (PK) | |
| | `idp_id` | |
| | `hash` | the token's hash; the IdP holds the token |
| | `created_at`, `expires_at`, `revoked_at` | |
| `scim_user` | `idp_id`, `external_id` (PK) | the IdP's id |
| | `subject_hash` | the link to `subject` |
| | `profile_sealed` | name and email, sealed to `admins_pub` |
| | `active` | |
| | `updated_day` | |
| `scim_group` | `idp_id`, `external_id` (PK) | |
| | `name_sealed` | sealed to `admins_pub` |
| | `parent_external_id` | the IdP's parent group, when it sends one (nesting) |
| | `group_id` | the workspace group it mirrors, once an admin maps it |
| `scim_membership` | `idp_id`, `group_external_id`, `member_external_id` (PK) | |
| | `member_kind` | `user` or `group` (a nested group is a member of its parent) |
| `proposal` | `proposal_id` (PK) | |
| | `kind` | `join`, `move`, `leave` (people), `group_create`, `group_move` (groups of the IdP) |
| | `subject_hash` | |
| | `payload_sealed` | what changes, sealed to `admins_pub` |
| | `state` | `open`, `approved`, `rejected`, `applied` |
| | `decided_by`, `log_seq` | the admin and the resulting team-log entry |
| | `created_day` | |
| `sync_agent` | `agent_id` (PK) | |
| | `kind` | `ldap`, `google`, `keycloak` |
| | `agent_pub` | it signs its pushes with this key |
| | `state` | |
| | `last_seen_day` | |
| `login` | `state` (PK) | an OIDC or SAML flow in progress |
| | `device_id` | |
| | `nonce`, `pkce_verifier` | |
| | `idp_id` | |
| | `expires_at` | minutes |

### 6.9 table: Key agent (local SQLite), every column of config, cursor, job and release_policy (summarized in bullets in architecture.md; every column is here)

| Table | Column | Meaning |
|---|---|---|
| `config` | `account_id`, `anchors` | |
| | `member_id` | its app principal |
| | `principal_key_ref` | |
| | `escrow_share_ref` | its share of the escrow key, as an HSM, KMS or Vault handle, or a file |
| | `policy` | which checks let it contribute automatically |
| `cursor` | `log_seq` | the last team-log entry it processed |
| `job` | `job_id` (PK) | |
| | `kind` | `rotate`, `recover`, `escrow_open`, `suspend`, `release` |
| | `subject` | member, space or group |
| | `state` | `waiting_hold`, `ready`, `done`, `failed` |
| | `not_before` | the end of the hold |
| | `attempts` | |
| | `created_at`, `done_at` | |
| `release_policy` | `policy_id` (PK) | |
| | `space_id` | |
| | `measurements` | the enclave measurements it may release to |
| | `expires_at` | |
| | `log_seq` | the signed entry that allows it |

### 6.9 table: Directory sync agent (local SQLite), every column of config, cursor and seen (summarized in bullets in architecture.md; every column is here)

| Table | Column | Meaning |
|---|---|---|
| `config` | `kind` | `ldap`, `google`, `keycloak` |
| | `source` | the LDAPS URL, Google domain or Keycloak realm |
| | `credential_ref` | |
| | `identity_url` | the identity service it pushes to |
| | `agent_key_ref` | |
| `cursor` | `token` | the LDAP `usnChanged`/`modifyTimestamp`, Google sync token or Keycloak event id |
| `seen` | `external_id` (PK) | |
| | `hash` | a hash of the last pushed record, so only changes are sent |

### 6.10 table: known gaps F1-F11 in today's engine, with where and shown by (also in bullets in architecture.md; the Where and Shown by columns are only here)

| # | Gap in today's engine | Where | Shown by |
|---|---|---|---|
| F1 | A file under a local symlinked folder is written through the link: the scan skips the link, but the path resolution, `create_dir_all` and the rename follow it | azul-storage `local.rs` `put`, `put_from` | sec-write-through-local-link |
| F2 | A missing root counts as an empty folder and is even recreated, so a folder of up to 10 files (the guard's minimum) is deleted everywhere; a mount point holding a stale copy defeats the guard at any size | azcloud-kit `sync/local.rs` `scan`, `session.rs` `pass`, `mod.rs` `mass_delete` | delete-root-deleted, delete-root-unmounted, delete-small-folder-emptied |
| F3 | An older space head is handled as a reset: nothing is deleted and newer files go up again, which heals a restore, but a replayed old head resurrects deleted files and makes conflict copies of everything edited since. The rules refuse an unannounced rollback (S15) and heal an announced restore (V3) | `sync/mod.rs` `run` | sec-remote-rollback, srv-restore-heals-from-clients, srv-offsite-lag-gap |
| F4 | Downloads are renamed in without fsync of the file or its folder; a power cut can leave an empty file under the real name | `local.rs` `write_atomically`, `put_from` | port-power-cut |
| F5 | A local delete is an unlink: there is no local trash | `LocalDrive::delete` | delete-goes-to-trash |
| F6 | The scan stats and opens by path after `readdir`; a link swapped in between is followed (a secret can be uploaded), a FIFO swapped in blocks | `local.rs` `scan_file`, `hash_file`; `mod.rs` `job_bytes` | sec-toctou-file-swap-upload, sec-fifo-swap-upload |
| F7 | `check_path_key` allows `:` and reserved device names; on Windows `PathBuf::push("C:x")` replaces the path and `a.txt:s` writes an alternate data stream (from the documented behaviour, not run) | azul-storage `key.rs`, azul-appkit `data.rs` `local_path` | sec-remote-traversal, port-windows-ntfs |
| F8 | At a fresh pairing, a local file whose bytes match a tombstone is deleted | `sync/merge.rs` `plan` | delete-relogin-tombstone-kept |
| F9 | Big downloads spool in the system temp folder, often a small tmpfs on Linux | `sync/mod.rs` `TempBlob` | port-huge-file |
| F10 | Keys are compared byte for byte, so a name in NFD on a Mac and NFC on the drive becomes two files | `sync/merge.rs` | port-nfc-nfd |
| F11 | The off-site copy is never read back, so a gap shows only at restore time | iso `s3d/offsite.rs` | srv-offsite-copy-audit |

### 6.10 table: the pass rules A1-A7, with scenarios (also in bullets in architecture.md; the scenarios column is only here)

| id | rule | scenarios |
|---|---|---|
| A1 | **The base** is a state database in the device's state folder (SQLite, mode 0600, never inside the root). Per file it keeps the remote key, the local spelling, the content hash, size, executable bit, and mtime, ctime, inode and device. Per pairing it keeps the root's id, the last head version seen and the restore epoch. A file whose size, mtime, ctime and inode are unchanged keeps its hash; anything else is hashed again | merge-same-size-same-mtime, delete-root-remounted, state-upgrade-migration, port-local-bitrot |
| A2 | **The watcher is a hint.** FSEvents, inotify or ReadDirectoryChangesW wake a pass for the changed folders; remote changes arrive as `watch` events (`head_changed`), with no polling. A full rescan runs at start, after wake, after any watcher overflow or error, and every 15 minutes. Changes made while the app was closed are found by the start scan | res-changes-while-stopped |
| A3 | **Three-way merge per file** (base, here, drive) on content identity: hash, executable bit, or link target. A delete on one side and a new file with the same bytes on the same side is a move, on both sides (no trash, no new upload). Folder renames compose by folder identity (a node id in the repository) | merge-edit-vs-delete, merge-rename-folder-is-move, merge-inode-reuse, merge-delete-folder-vs-new-file, merge-case-only-rename, merge-rename-compose |
| A4 | **A journal** records every multi-step change before it starts: a download into its temp file, a conflict (copy uploaded, local rename, download), a move into the trash, a two-step case rename. At start, recovery finishes or rolls back what a crash left. Without it, a crash after a conflict's commit makes a second conflict copy | res-crash-points, res-kill9-random |
| A5 | **Atomic download:** a temp file in the target's own folder (the same filesystem, never the system temp folder) is written while hashing. If the hash does not match, the temp file is removed. Otherwise the file is fsynced, the target is checked to be still as scanned, the temp file is renamed in and the folder is fsynced. The old version is whole until the rename | res-crash-points, res-disk-full, res-truncated-download, merge-sleep-resume, port-power-cut, sec-hardlink-outside |
| A6 | **Upload of a file that holds still:** fstat before, hash while reading, fstat after (size, mtime, ctime, link count). It must equal what the scan hashed; a file deleted while read is not committed. A file modified within the settle period (2 s) is taken once it is quiet, and is never a delete meanwhile | res-changed-while-uploading, res-growing-file, sec-toctou-file-swap-upload |
| A7 | **Commit:** packs first, then the signed entry of the space's log (5.9), then the head by `head_set` with the expected version. A lost race reads the head again, merges again and retries; packs already stored stay. The repository names its format features, and a client that does not know one changes nothing | res-partition-mid-transfer, res-sleep-mid-commit, res-crash-points, delete-newer-format-readonly |

### 6.10 table: the conflict rules C1-C4, with scenarios (also in bullets in architecture.md; the scenarios column is only here)

| id | rule | scenarios |
|---|---|---|
| C1 | **Never overwrite.** When both sides changed, the drive's version (the first committer) keeps the name. This side's version becomes `name (conflict <device> <YYYY-MM-DD>).ext`, then ` 2`, ` 3`, never reusing an existing copy's name, and the copy syncs to every device. A file against a folder of the same name keeps both, and both devices list it | merge-offline-edit-both, merge-file-vs-folder, merge-versions-no-false-conflict, res-sleep-mid-commit |
| C2 | **An edit beats a delete**, in either order, and a new file in a deleted folder survives | merge-edit-vs-delete, merge-delete-folder-vs-new-file, res-offline-edits-reconnect |
| C3 | **No last-writer-wins and no time-based decision.** A clock a year off changes the conflict copy's date, never which version survives. Repeated edits from one device never produce a conflict | merge-clock-skew, merge-versions-no-false-conflict |
| C4 | **A first sync of two non-empty sides is a union.** Same bytes agree, different bytes become a conflict copy, and nothing is deleted (no mirror mode) | merge-first-sync-both-sides |

### 6.10 table: the delete rules D1-D7, with scenarios (also in bullets in architecture.md; the scenarios column is only here)

| id | rule | scenarios |
|---|---|---|
| D1 | **A mass-delete breaker that cannot be bypassed.** A plan is held for the user when it deletes more than 10 files and more than half of the folder, or every file of a folder of at least 2. One confirmation on the device that made the deletes is carried in their tombstones, so other devices apply them into their trash without asking again. A renamed folder is a move, not a delete | delete-mass-delete-held, delete-small-folder-emptied, delete-remote-emptied, delete-one-subfolder, merge-rename-folder-is-move |
| D2 | **Deletes are recoverable.** A delete here moves the file into `<root>/.azlin/sync/trash/<date>/`, on the root's own filesystem, so it is a rename. The space keeps tombstones and versions for 90 days, and they do not count towards the quota (their size is shown as its own line). A share participant's delete lands in the owner's trash and versions too | delete-goes-to-trash, delete-share-participant-deletes, delete-one-subfolder, merge-inode-reuse |
| D3 | **The root's identity.** At pairing the engine writes `<root>/.azlin/sync/root-id`. A pass whose root is missing, is not a folder, or lacks that marker changes nothing anywhere and says so. A root plugged in again (a new device id) is recognised by the marker. Disks mounted inside the root are never walked into | delete-root-deleted, delete-root-unmounted, delete-root-remounted, delete-root-moved, sec-mount-inside-root |
| D4 | **A loop detector.** If a file's state returns to one it had within the hour, three times (deleted and restored, version A, B, A), it is frozen and the user is asked. A file that grows (a log) never repeats a state, so it never trips | delete-loop-detector, delete-one-subfolder |
| D5 | **No login path removes a file.** Logout, unpairing, uninstall, re-login, lost or corrupted state, and moving the root never delete anything. At a fresh pairing, a local file the drive deleted meanwhile is kept and listed, and is not sent again until the user chooses (this fixes F8) | delete-unpair-keeps-files, delete-relogin-tombstone-kept, delete-state-lost, delete-root-moved, state-upgrade-migration |
| D6 | **An incomplete read is never a deletion.** These are all unknown, never deleted: a file or folder that cannot be opened; a remote entry that cannot be read (it fails to decrypt, it names no content); a corrupt repository; a file still settling; whatever a link or a mounted disk now hides where a synced folder was; a file an app is saving (its old bytes sit for a moment in an ignored temp file of the same folder); and anything while the repository has unknown format features. Nothing below such an item is deleted until a complete, clean read | delete-unreadable-not-deleted, delete-remote-entry-unreadable, delete-remote-index-corrupt, delete-remote-emptied, delete-state-lost, sec-folder-replaced-by-link, port-office-save-interrupted, res-growing-file |
| D7 | **Every destructive step is logged** in the device's operations log: a move into the trash, an overwrite, a conflict rename, a move | delete-mass-delete-held, delete-goes-to-trash, delete-loop-detector |

### 6.10 table: the names, files and filesystems rules P1-P14, with scenarios (also in bullets in architecture.md; the scenarios column is only here)

| id | rule | scenarios |
|---|---|---|
| P1 | **Case collisions:** two drive names that one disk takes for the same name (`Report.txt` and `report.txt` on APFS or NTFS). The one already here, otherwise the one committed first, comes down; the other is listed and stays on the drive. Nothing is overwritten. A case-only rename is a rename on both sides | port-case-collision-remote, merge-case-only-rename, sec-case-collision-attack, port-linux-nfd-distinct |
| P2 | **NFC and NFD:** the original bytes are stored and names are compared in NFC. A local NFD name and the drive's NFC name are one file, and ignore rules match in NFC | port-nfc-nfd, port-linux-nfd-distinct |
| P3 | **Windows reserved names** (CON, aux, `nul.tar.gz`, COM¹), trailing dots and spaces, and paths past MAX_PATH. Valid elsewhere, flagged there | port-windows-names, port-long-names, port-windows-ntfs |
| P4 | **Forbidden characters per system and per disk.** Refused everywhere: NUL, controls (C0, DEL, C1), backslash, noncharacters, invalid UTF-8. Refused on Windows: `<>:"\|?*`. Each root is probed for what its filesystem refuses (Linux's vfat and exfat refuse `?` and `:` and strip trailing dots; macOS's drivers map them) | port-control-chars, port-windows-names, port-fat-exfat-roots |
| P5 | **A name valid here and not elsewhere** is synced here and listed for the system that cannot hold it. On that system it stays on the drive and is listed. A rename into such a name keeps the old copy there | port-windows-names, port-long-names, port-case-collision-remote, port-fat-exfat-roots |
| P6 | **Mode bits and attributes.** The user's executable bit syncs as part of the file. Group and other bits and setuid/setgid/sticky never come from a remote entry: at most `rwxr-xr-x`. Modification times travel and are set on downloads. Extended attributes, resource forks and flags are not synced, and the folder's status says so once | port-exec-bit, port-mtime-roundtrip, sec-setuid-from-remote, port-xattrs-policy |
| P7 | **0-byte files** are real files, and a file truncated to 0 bytes syncs as 0 bytes. A failed download never leaves a 0-byte file. Sparse files arrive byte for byte. Empty folders are repository entries | port-sparse-zero-byte, port-empty-folders |
| P8 | **Huge files** stream in parts both ways, are never held in memory, and resume. A file too big for the target filesystem (FAT32's 4 GiB - 1) is listed, never truncated | port-huge-file |
| P9 | **Locked files** (Word, a database) are retried with backoff and listed. The rest of the pass goes on | port-locked-file, port-windows-ntfs |
| P10 | **Atomic saves are one change:** write-temp-then-rename, Word's rename dance, editors' backups and swap files. A pass in the middle of a save deletes nothing (D6), and no conflict copy ever lands inside `.git` | port-office-save, port-office-save-interrupted, port-editor-save, port-git-repo |
| P11 | **Ignored files** never go up or come down: the systems' bookkeeping (`.DS_Store`, `Thumbs.db`, `desktop.ini`, `._*`, `.Trashes`, `$RECYCLE.BIN`, `lost+found`, `.Trash-*`), temp and lock files, `.git/`. Plus the folder's own ignore file, which syncs. Excluding or including again deletes nothing | port-ignored-system-files, port-selective-sync, port-office-save, port-editor-save, port-git-repo, port-office-lock-folder-delete |
| P12 | **Time is a hint, never the decision.** The cache key includes ctime, which no tool can set back, so `touch -r` and `rsync -t` edits are seen. Times from 1970 to 2100 and future times are accepted. A touch alone sends nothing | merge-same-size-same-mtime, merge-clock-skew, port-mtime-roundtrip, merge-inode-reuse |
| P13 | **On-demand files** (macOS File Provider, Windows Cloud Files, FUSE on Linux; a second local backend, below): bytes are dropped only after the drive acknowledged them with a matching hash, OS eviction never loses a version, and toggling the mode deletes nothing | placeholder-write-back, placeholder-evict-only-uploaded |
| P14 | **FAT32 and exFAT** (USB sticks, SD cards): 2-second times and unstable inode numbers cause no churn, and their name and size limits are probed and listed | port-fat-exfat-roots, port-huge-file |

### 6.10 table: the failure rules E1-E8, with scenarios (also in bullets in architecture.md; the scenarios column is only here)

| id | rule | scenarios |
|---|---|---|
| E1 | **Offline edits** (edits, deletes, moves) merge on reconnect under C1 and C2 | res-offline-edits-reconnect, merge-offline-edit-both, res-server-down-long, res-soak-two-devices |
| E2 | **Sleep and resume:** a pass frozen for any time re-checks every file before it writes; a full rescan follows the wake | merge-sleep-resume, res-sleep-mid-commit, res-changes-while-stopped, res-growing-file |
| E3 | **Disk full:** a download that cannot fit, keeping a reserve free (default 1 GiB, a setting), is not started. One that hits ENOSPC anyway leaves the old version whole and no temp file. Other files go on | res-disk-full, sec-share-quota-dos |
| E4 | **Quota exceeded** (`quota_exceeded`): per file, listed, the local file untouched; the files that fit go up | res-quota-exceeded |
| E5 | **Network loss mid-transfer:** parts resume; the repository never names a pack that is not stored | res-partition-mid-transfer, res-changed-while-uploading, res-netem-lossy-link, mobile-restore |
| E6 | **Per-file retry, never a global stall.** Exponential backoff with jitter and a ceiling for server failures; `retry_after` and `overloaded` (with its alternatives) are honoured, never asked early. A file that keeps failing is listed every pass while the others go on. Revoked credentials (`revoked`) say "sign in again" and keep the edits | res-5xx-per-file-retry, res-429-retry-after, res-one-file-keeps-failing, res-server-down-long, res-credentials-revoked, port-locked-file |
| E7 | **Many small files:** packed into 4 MiB packs (AZP2), many operations in flight, one commit per batch. The measurement is 20,000 files of a few KiB, up and down, in one sitting: under 10 minutes to the stage-0 server over 100 Mbit/s **est.**, and nothing is sent again on the next pass | res-many-small-files, res-many-small-files-20k, perf-delta-upload |
| E8 | **kill -9 at any moment** converges in the next pass: no temp file left, no doubled conflict copy, nothing lost | res-crash-points, res-kill9-random, res-soak-two-devices, port-power-cut |

### 6.10 table: the rules for other devices and other people M1-M2, with scenarios (also in bullets in architecture.md; the scenarios column is only here)

| id | rule | scenarios |
|---|---|---|
| M1 | **Other devices and share participants are untrusted input.** Every remote entry is checked before it touches the disk: its structure, its name, its kind (links), its size, its path through local links. A bad entry is listed and frozen, never "deleted" (D6) | delete-remote-entry-unreadable, delete-share-participant-deletes, sec-remote-traversal, sec-remote-link-objects, sec-case-collision-attack, sec-quarantine-mark |
| M2 | **The server is untrusted too** (end-to-end encryption). Every byte is checked against its hash and its authenticated encryption, pointers against their author's signature, and the head never goes back (S15). Responses are keyed by account and a foreign one is dropped | sec-wrong-bytes, sec-remote-rollback, delete-remote-index-corrupt, sec-never-mix-accounts, crypto-malicious-server |

### 6.10 table: the encryption, packing and compression rules I1-I2, with scenarios (also in bullets in architecture.md; the scenarios column is only here)

| id | rule | scenarios |
|---|---|---|
| I1 | **Content is AZL2** (5.7): files are cut into content-defined chunks, sealed under keys derived from the space's `K_chunk`, and packed into AZP2 packs (a pack is rewritten, never edited). The repository's pointer names the file version, its chunks and its plaintext BLAKE3. A batch from one pass fills packs of its own. Keys for shared spaces travel as wraps in the same commit as the files. Deduplication happens only within one space, never across spaces, accounts or a purge | res-many-small-files-20k, crypto-malicious-server, crypto-keys-and-recovery, crypto-no-plaintext-no-dedup, perf-delta-upload |
| I2 | **Compression (azlin-compress):** the decoder's `max_decoded_len` is the file's declared size from its sealed pointer, and the declared size is checked against the local disk (E3) before any download. A stream that would grow past it is stopped, nothing is written and the file is listed | sec-decompression-bomb |

### 6.10 table: the user-visible rule O1, with scenarios (also in bullets in architecture.md; the scenarios column is only here)

| id | rule | scenarios |
|---|---|---|
| O1 | **A per-file problem list, no silent skips.** Every skipped, refused, held, frozen or failing file is listed with a code and a reason, and stays listed until it is resolved: links, special files, names, collisions, unreadable files, settling files, quota, disk, locks, loops, held deletes, sign-in, updates. "Up to date" means nothing is pending and nothing was skipped. Names are shown escaped (S12) | the scenarios that name O1 (each checks that its problem is listed), from sec-symlink-out-file to res-credentials-revoked |

### 6.10 table: the security rules S1-S19, with scenarios and the mutants each catches (also in bullets in architecture.md; the scenarios and catches columns are only here)

| id | rule | scenarios | catches |
|---|---|---|---|
| S1 | **Links in the root are inert.** They are never followed when scanning or reading. With the strict default they are listed and skipped. A pairing may sync relative links whose target stays inside the root as link objects. A synced folder replaced by a link keeps its drive copy (D6). A link loop ends the scan | sec-symlink-out-file, sec-folder-replaced-by-link, sec-remote-link-objects, sec-toctou-file-swap-upload | follow-symlinks |
| S2 | **Nothing is ever written through a link,** whether a remote device made it or the user did. A remote link pointing out of the root (`../../`, absolute, `/etc`) is never created. A remote file under a local link (F1) is refused and listed | sec-write-through-local-link, sec-remote-link-objects, sec-toctou-dir-swap, sec-toctou-racer | follow-symlinks |
| S3 | **TOCTOU:** a folder swapped for a link between the scan and the write makes the descriptor walk fail, never redirect. A file swapped for a link or a FIFO before its upload is refused by `O_NOFOLLOW`, `O_NONBLOCK` and the inode check. The target is checked again right before the rename | sec-toctou-dir-swap, sec-toctou-racer, sec-toctou-file-swap-upload, sec-fifo-swap-upload | follow-symlinks, no-change-check |
| S4 | **Hard links:** a download replaces the name by rename and never writes into the shared inode, so a hard link of a file outside the root never carries a remote write out. Hard links inside the root sync as independent files | sec-hardlink-outside | write-in-place |
| S5 | **Windows junctions and reparse points** count as links (S1, S2) | port-windows-ntfs | |
| S6 | **macOS aliases** are small files and sync as such; their target is never resolved | sec-macos-alias | |
| S7 | **Mount points and bind mounts inside the root** are never walked into (another `st_dev`, or on Linux a mount-table entry, since bind mounts share `st_dev`). Unmounting one deletes nothing | sec-mount-inside-root, sec-bind-mount-inside-root | cross-mounts |
| S8 | **Traversal in remote names** is refused before any path is built: `..`, `.`, empty segments, absolute paths, UNC, drive letters and drive-relative names (`C:x`, `dir/C:x` on Windows), backslashes, NUL, controls, overlong or invalid UTF-8, and alternate data streams (`file:stream`) on Windows. The policy runs on the whole key and on each segment | sec-remote-traversal, port-control-chars, port-windows-ntfs | no-name-check |
| S9 | **FIFOs, sockets and device files** are listed and never opened, so a pass cannot block forever | sec-fifo-socket, sec-fifo-swap-upload, sec-device-file | special-open |
| S10 | **No setuid, setgid, sticky or group/other write bits from a remote entry;** at most the executable bit | sec-setuid-from-remote | mode-apply |
| S11 | **A case or normalization collision is an attack vector:** a participant's `Report.pdf` or decomposed `résumé.pdf` never overwrites the victim's file. Two layers stop it, the name fold (P1) and the re-check before the rename (A5) | sec-case-collision-attack | fold-blind, fold-blind+no-recheck |
| S12 | **Confusable names** (a right-to-left override that turns `.exe` into `.pdf`, invisible characters, mixed scripts, look-alike dots and slashes) are flagged and always shown escaped (`invoice<U+202E>fdp.exe`) | sec-unicode-confusables | silent-skip |
| S13 | **Decompression bombs** stop at the declared size (I2) | sec-decompression-bomb | no-bomb-cap |
| S14 | **Quota exhaustion through shares.** A participant's writes count against the participant's own quota, with a per-share cap set by the owner (the grant's `payer` and `cap_bytes`, 5.4). On the client, downloads keep the disk reserve (E3), so another person's files never fill the victim's disk, and the victim's own work still syncs | sec-share-quota-dos, share-links-and-revocation | no-reserve |
| S15 | **A malicious server:** bytes that do not match the hash and short bodies are refused and the old version stays. A space head older than the last one seen is refused, unless the metadata group's signed restore announcement raised the restore epoch (V3) | sec-wrong-bytes, res-truncated-download, sec-remote-rollback, srv-restore-heals-from-clients, crypto-malicious-server | no-verify, no-rollback-check |
| S16 | **Ignore-file changes by others are shown:** files that stop syncing because someone changed the shared ignore file are listed, never quietly left behind | sec-ignore-file-hijack, port-selective-sync | silent-skip |
| S17 | **The engine's own bookkeeping** (`.azlin/` at the root: the marker, the trash) cannot be named by a remote key, so the root marker cannot be overwritten | sec-reserved-names | no-name-check |
| S18 | **Quarantine for other people's files:** a file from a share participant, a program, script or macro document changed by a device that is not the user's own, and every unverified version (6.12) gets `com.apple.quarantine` on macOS or Mark of the Web on Windows, so Gatekeeper and SmartScreen check it before it runs | sec-quarantine-mark | |
| S19 | **Local secrets:** the state folder is 0700 and its files 0600 (they name every file). Keys live in the OS keyring, never in argv or logs, and file names never go into crash reports | sec-local-secrets-hygiene | |

### 6.10 table: the storage-side rules V1-V7, with scenarios (also in bullets in architecture.md; the scenarios column is only here)

| id | rule | scenarios |
|---|---|---|
| V1 | **A node lost during an upload loses nothing acknowledged whose shards are home** (saved means k + 1 fsynced shards, and what is promised before the last one is home stands in 2.12); the client retries until its commit lands | srv-node-lost-during-upload |
| V2 | **A partition between datacenters** (2.10) makes writes wait and retry; the client never sees a delete | srv-dc-partition |
| V3 | **A restore from the off-site copy is announced** (a restore epoch the metadata group signs) and heals from the clients. Files committed during the copy's lag are sent again by the devices that hold them, never deleted. An unannounced older head is still refused (S15) | srv-restore-heals-from-clients, srv-offsite-lag-gap |
| V4 | **A restore onto a replacement** (`azctl server approve --replaces`, the restore drill), point-in-time restores and moves between clusters keep trash, versions and every committed file; the clients converge without deletes | srv-restore-onto-replacement, srv-point-in-time-restore, srv-offsite-lag-gap, srv-restore-heals-from-clients |
| V5 | **A corrupt shard or pack is found and healed** (scrub, BLAKE3 on every read); the client never gets wrong bytes, and object churn causes no spurious errors | srv-corrupt-shard-healed, srv-small-object-churn |
| V6 | **The off-site copy is audited.** A periodic read-back of a sample plus a listing diff finds a gap before any restore needs it (F11) | srv-offsite-copy-audit |
| V7 | **An active user's data is never deleted by policy.** Quota overage, expiry, failed payments, smaller plans, inactivity and abuse flags lead to read-only, with numbered notices, an audit log and a human review before any deletion. An unpaid account past its read-only time is locked and its data moved (never deleted) to offline storage after a verified export, with its registry segment, kept up to ten years as the terms say at signup (5.17); its proven owner who pays three months gets it back | srv-account-never-deleted |

### 6.10 table: the competitors' 15 lessons mapped to rules and example scenarios (summarized in architecture.md with three examples; every row is here)

| # | Lesson | Rules | Scenarios (examples) |
|---|---|---|---|
| 1 | An incomplete read is never a deletion | D6, D3, A6 | delete-unreadable-not-deleted, delete-remote-entry-unreadable, delete-remote-emptied, delete-root-unmounted, sec-folder-replaced-by-link, res-growing-file |
| 2 | Deletes need positive evidence and a brake, local deletes are recoverable | D1, D2, D7 | delete-mass-delete-held, delete-small-folder-emptied, delete-one-subfolder, delete-goes-to-trash, delete-backup-mode |
| 3 | Transitions (upgrade, reinstall, re-login, mode changes) never re-mirror | D5, A7 | delete-state-lost, delete-relogin-tombstone-kept, delete-unpair-keeps-files, delete-newer-format-readonly, state-upgrade-migration |
| 4 | Never drop the only copy | A5, P13, E3 | placeholder-evict-only-uploaded, res-disk-full, srv-restore-heals-from-clients |
| 5 | Detect change by content, not mtime or inode | A1, A3, P12 | merge-same-size-same-mtime, merge-inode-reuse, merge-clock-skew, port-mtime-roundtrip |
| 6 | One name policy for every system, visible per file | P1-P5, S8 | port-case-collision-remote, port-nfc-nfd, port-windows-names, port-long-names, port-control-chars |
| 7 | Renames and moves compose | A3 | merge-rename-folder-is-move, merge-rename-compose, res-offline-edits-reconnect |
| 8 | An atomic save is one replace; conflicts are visible, never inside structured data | P10, C1 | port-office-save-interrupted, port-office-save, port-git-repo |
| 9 | Never upload a moving file or commit a partial transfer | A5, A6, E5 | res-growing-file, res-changed-while-uploading, res-truncated-download, res-partition-mid-transfer |
| 10 | No silent states, bounded retries | O1, E6, D4 | res-one-file-keeps-failing, res-429-retry-after, delete-loop-detector |
| 11 | Symlinks are inert, every path is contained | S1-S3, S7, S8 | sec-write-through-local-link, sec-remote-link-objects, sec-toctou-dir-swap, sec-remote-traversal |
| 12 | Never mix accounts | M2 | sec-never-mix-accounts |
| 13 | The server must not delete an active user's data, and must not lie | V5, V6, V7 | srv-account-never-deleted, srv-corrupt-shard-healed, srv-offsite-copy-audit |
| 14 | End-to-end encryption's own failure modes | I1, M2, S15 | crypto-malicious-server, crypto-keys-and-recovery, crypto-no-plaintext-no-dedup |
| 15 | Mobile upload is resumable, idempotent and loud | E8, O1 | mobile-camera-upload, mobile-restore |

### 6.10 table: the go-live items and their answers (also in bullets in architecture.md)

| Item | Answer |
|---|---|
| The client never deletes as a side effect; a loop detector stops and asks | D1-D7: every delete needs a complete read and passes one breaker; trash and versions come first; every destructive step is logged; A-B-A loops freeze |
| No logout, uninstall or re-login path removes local files | D5: unpairing forgets the state only. A re-pair agrees by hash and never deletes; a file deleted elsewhere meanwhile is kept and asked about |
| Many small files must not collapse; measure 20,000 | E7 and I1: packing with one commit per batch; `res-many-small-files-20k` with `--adapter engine` is the check |
| Versioning and trash from day one, their size shown apart from the quota | D2: local trash plus 90 days of versions, outside the quota, shown as their own line |
| Linux client and command line at launch, not beta | One library: `azcloud sync` and AzDrive call it, and the VM matrix runs every scenario on ext4, xfs, btrfs, FAT32, exFAT and case-folding ext4 |

### 6.11 table: Google Workspace products, their Azlin names and apps (also in bullets in architecture.md)

  | Google Workspace | Azlin | App (azul `examples/`) |
  |---|---|---|
  | Gmail | `mail.azlin.io` | azul-mail |
  | Calendar | `calendar.azlin.io` | azul-calendar |
  | Drive | `drive.azlin.io` | azul-drive |
  | Docs, Sheets, Slides | `docs.azlin.io` | azul-writer, azul-sheets, azul-show |
  | Meet, Chat | `meet.azlin.io` | azul-meet (AzChat is the same code, 6.5) |
  | Contacts | `contacts.azlin.io` | azul-contacts |
  | Keep, Tasks | `notes.azlin.io`, `tasks.azlin.io` | azul-notes, azul-tasks |
  | Forms, Sites | ShareDot pages (6.13) | a template each |
  | Vids | | azul-videocut |
  | Cloud Search, assistant | | azul-search, on-device intelligence (6.7) |
  | Password manager | `passwords.azlin.io` | azul-password-manager |
  | Admin console, Groups, Vault | AzWorkspace (8) | groups, retention, holds, the compliance journal |
  | Photos | AzDrive's photo view (owner): a folder with many photos is detected and shown as a timeline | azul-drive |

### 6.11 table: platform layer, desktop and phone compared with the browser (also in bullets in architecture.md)

  | Port | Desktop and phone | Browser |
  |---|---|---|
  | network | UDP sockets | the WebSocket bridge |
  | keys | the OS keychain (Secure Enclave, TPM) | a passkey (below) |
  | local state | files | the origin's private file system (OPFS) and IndexedDB |
  | folders | any folder syncs | a folder the user picks syncs where the browser allows it (the File System Access API in Chromium); elsewhere browse, preview, upload and download |
  | crypto | native, SIMD | wasm SIMD in a Web Worker |

### 7.1 table: the four starting paths, what each asks and never asks (also in bullets in architecture.md)

| Path | It asks | It never asks |
|---|---|---|
| **"just me or my family"** | domain (optional), mail choice, storage, invite family | identity providers, policies, groups |
| **"I'm setting this up for my business"** | all of setup, then: login system, people and groups, policies (each with a recommended default), device approval | anything technical without a plain-language default |
| **"my company already uses Azlin"** (employee) | work address (the workspace is found through `_azlin.<domain>`), the company's sign-in, approval of this device | anything about setup |
| **"I'm IT, deploying to many devices"** | which workspace, which settings to lock | nothing on the devices: they arrive configured |

### 7.2 table: admin roles (also in bullets in architecture.md)

  | Role | May |
  |---|---|
  | owner | everything, billing, owners |
  | admin | members, devices, groups, spaces, policies in its scope |
  | group admin | the same, limited to one department |
  | helpdesk | **open** device requests and suspend; never approve alone |

### 7.2 table: resource roles and their mechanisms (also in bullets in architecture.md)

  | Resource | Roles | Mechanism |
  |---|---|---|
  | space | manager, editor, viewer, uploader | grants |
  | mailbox | owner, delegate (read; send on behalf), viewer | grants on the mail space; "send on behalf" is enforced by the sending relay, and the `Sender` header names the assistant |
  | calendar | owner, editor; free/busy | grants; free/busy is the availability space |
  | meeting rules | creator, member, guest | the meet service's own rules, set by admins through its admin API with a member assertion |
  | conversation | manager, member | grants on the conversation space |

### 7.3 table: identity providers, sign-in and people and groups (also in bullets in architecture.md)

| Identity provider | Sign-in | People and groups |
|---|---|---|
| Microsoft Entra ID | OIDC (also SAML) | SCIM push to the identity service |
| Okta | OIDC, SAML | SCIM push |
| Google Workspace | OIDC | Directory API pull by the company's sync agent (read-only service account; `users.watch`; Reports API for groups). Google's SCIM to custom apps is a beta with users only |
| Authentik | OIDC, SAML | SCIM push (users, groups, membership) |
| Keycloak | OIDC, SAML | no SCIM push (since 26.8 it only receives): its admin API or LDAP federation, pulled by the sync agent |
| JumpCloud | OIDC, SAML | SCIM push |
| on-premises AD / LDAP | through the company's IdP | the directory sync agent the company runs, reading LDAPS. Azlin never reaches into the company network |

### 7.3 table: provisioning, what happens per identity provider event (also in bullets in architecture.md)

  | IdP event | What happens |
  |---|---|
  | joiner | a **proposal**: a pending member with groups; an admin approves in AzWorkspace (a quorum for sensitive groups) |
  | mover | a proposal for the group changes; IdP group mirroring **never grants keys on its own** |
  | leaver | attestations stop at once; the identity service signs `member_suspend` by delegation; the key agent (if any) or the next admin device starts the offboarding (7.11) |

### 7.5 table: a new device for an existing person, the ways and their requirements (also in bullets in architecture.md)

| Path | Requirements | Wait |
|---|---|---|
| **the person's own device** (the usual way) | six words compared; that device wraps the member key | none |
| **a second owner**, or for somebody who is no owner as many admins as the quorum asks | their signatures; the new device makes a new member key | none with a passkey, else 24 hours |
| **the paper code** | the code; it signs in with a key of its own | 48 hours |
| **two contacts** | their two cards together | 14 days |
| **escrow** (managed members) | a fresh SSO attestation for the person (necessary, never sufficient), **plus** escrow opened by the threshold (7.6) | `escrow_open_wait_s` |

### 7.5 table: a new set of ways back, always made by a device of the person

| Who signs beside the device | Wait |
|---|---|
| a second owner, or an admin for somebody who is no owner | none |
| the paper code | 48 hours |
| two contacts | 14 days |
| nobody | 30 days |
| the first set, with `genesis` or `member_join` | none |

### 7.8 table: secrets, who holds them, when they rotate (also in bullets in architecture.md)

| Secret | Held by | Rotates |
|---|---|---|
| device keys | the device, hardware-bound | reinstall or loss |
| member key | wrapped to the member's devices (and escrow if managed) | device compromise |
| group and space keys | wrapped to members and groups | every removal (forward); on a schedule if policy says |
| link and request keys | the link's fragment; the ingress (public half only) | expiry, revocation; the mailbox request at its owner's offboarding |
| DKIM key | the sending relay only | the relay's schedule; never on devices |
| escrow key shares | admins' devices and the key agent's HSM/KMS | a ceremony when a holder leaves |
| OIDC client credentials, SCIM token hashes | the identity service | key rollover; schedule; when an admin leaves |
| LDAP and Google credentials | the company's sync agent | the company's schedule |
| ingress requests | `azlin-deliver` | expiry; mailbox owner's offboarding |
| Cloudflare API token | account-owned (8.3), scoped (DNS, Workers), kept in each admin device's keychain, long-lived and revocable | when an admin leaves |
| map, release, payments keys | operator Keychain; the payments service, with 2-of-3 shares (2.4) | ceremonies (D34, D40) |
| a cluster's root key | its recovery kit only, offline (2.19) | never; it vouches for each new map key |
| a metadata group's identity and credential keys | the voters, sealed through the Raft log (2.4) | the credential key every 30 days, certified by the identity key |

### 7.10 table: who must know and the channel (also in bullets in architecture.md)

| Who must know | Channel |
|---|---|
| people with access to the space | the change itself, through `watch` |
| internal people without access (an invitee, a mention) | a sealed notice dropped into their inbox space through its request |
| external people | mail: iCalendar REQUEST/CANCEL (iTIP over iMIP, RFC 5546, 6047), share notices, meeting summaries, through the sending relay |
| people in a live call or conversation | the peers, directly over iroh (6.4) |

### 8.1 table: AzWorkspace, AzCtl and the apps compared (for, sets up, manages, lives in) (also in bullets in architecture.md)

| | AzWorkspace (user) | AzCtl (operator) | Apps (AzDrive, AzMail, AzMeet, AzCalendar, AzContacts, AzNotes, AzChat) |
|---|---|---|---|
| For | non-technical people: a person, a family, a small company's owner, a team admin | technical people: Azlin's operators, a self-hoster's IT | everyone |
| Sets up | Cloudflare account, domain, mail, DNS, storage choice, meetings, people, the company's identity, key agent, relay | a storage cluster: servers, ISO, map, releases, backups; Azlin's operator services | nothing: sign in |
| Manages | people, groups, spaces, mail addresses, policies, offboarding, billing for storage | capacity, health, repair, rollouts | the user's own data |
| Lives in | the azul repository, on `azcloud-kit` | the azul repository (`apps/azctl`, `iso/crates/azctl`) | the azul repository |

### 8.3 table: what each Google export holds and where AzWorkspace imports it (step 11) (also in bullets in architecture.md; indentation of the list item removed)

| Google | The export holds | Imported into |
|---|---|---|
| Drive | files; Docs, Sheets and Slides as `.docx`, `.xlsx`, `.pptx` | AzDrive; azul-writer, azul-sheets and azul-show open them |
| Gmail | `.mbox`, labels in the `X-Gmail-Labels` header | the mail space, labels as labels |
| Calendar | `.ics` per calendar | AzCalendar |
| Contacts | `.vcf` | AzContacts |
| Keep | HTML and JSON | AzNotes |
| Tasks | JSON | AzTasks |
| Chat | JSON per space | AzChat conversation spaces |
| Photos | the files and a JSON per photo with time and place | AzDrive, time and place kept |
| users, groups | the admin's user and group lists, or the directory sync agent | AzWorkspace (7.3) |

### 8.4 table: Azlin's names and what runs at each (also in bullets in architecture.md)

| Name | What runs there |
|---|---|
| `storage.azlin.io` | storage seeds |
| `meet.azlin.io` | the public meet service: rendezvous only |
| `azlin.io` | a static page: app downloads, the Impressum with the legal address (3.9), the target of requests and invites (opened by the apps) |
| `drive.azlin.io` | AzDrive for the browser, where links open, and its bridge (6.11) |
| `mail.azlin.io` | AzMail for the browser: static files, a front end only (6.3) |
| `calendar.azlin.io`, `contacts.azlin.io`, `docs.azlin.io`, `notes.azlin.io`, `tasks.azlin.io`, `passwords.azlin.io` | the other apps for the browser, named as Google names its own (6.11) |
| `pay.azlin.io` | the payments service: return pages, card fields, webhooks |

### 8.5 table: the areas AzWorkspace manages, their contents and what each is built on (also in bullets in architecture.md)

| Area | Contents | Built on |
|---|---|---|
| People | invite, roles, devices, suspend, offboard | team log |
| Groups | nested groups, proposals from the IdP | team log, group keys |
| Spaces | shared drives, team folders, conversations, access, external sharing, links | spaces, grants, chains |
| Mail | addresses, aliases, lists, shared mailboxes, ingress health, sending relay | the ingress's and relay's admin APIs |
| Meet and chat | who may create and join, guests, recording policy, conversations | the meet service's admin API; conversation spaces |
| Security | policies, SSO and SCIM, escrow holders, key agent, audit, retention and holds | sections 5 and 7 |
| Billing | the storage plan, seats; invoices kept by the client (decided) | prices from the seeds, the provider's checkout, the payments service |
| Leaving | "export everything, decrypted": files as folders, mail as mbox, calendars as ics, contacts as vcf | the apps' export; the published format and the reader CLI (below) |

# R13 tables (section 11 build plan, 12 measured at the end and risks, 14 earlier decisions): every table of lines 5060-5440 verbatim

### 11.1 table: phase 1 build units S1-S48 (id, unit, main places, depends on)
(also in bullets in architecture.md: id, name and dependencies only)

| Id | Unit | Main places | Depends on |
|---|---|---|---|
| S1 | Kernel options: `BPF_SYSCALL`, `BPF_JIT`, `BPF_JIT_ALWAYS_ON`, `BPF_UNPRIV_DEFAULT_OFF`, XDP, `NF_TABLES_NETDEV`, `WIREGUARD`, `IO_URING` (+ sysctls) | `kernel/common.config`, profiles | - |
| S2 | Software floor (and the node-side map check: classes that cannot survive their failure domain are refused): netdev chain, notrack on the QUIC port, meters, ICMP policy, drop not reject, sysctls, counters; no TCP listener, inbound TCP dropped except replies; `s3s` and all HTTP surfaces deleted | `init/firewall.rs`, `init/mod.rs` | S1 |
| S3 | XDP program and loader (aya; the eBPF crate on its own pinned nightly + bpf-linker; the object's hash in the release manifest) | new `azlin-xdp`, `azlin-xdp-ebpf` | S1 |
| S4 | Eight databases (with `azctl db rotate` and `azctl db move`): schemas and migrations per database, `azctl schema apply --db`, one Hrana connection each, the libsql descriptor, the signed endpoints document, tokens after admission and tested before a node switches, node-signed rows, every reader and writer re-pointed | `iso/schema/`, `azlin-proto`, `azinit`, `azctl`; the standby copies and `azctl db failover` (4.2) | closeout lanes |
| S5 | **Contract 4 first**: every CBOR schema of section 5, verb numbers, status codes, golden fixtures; `docs/NATIVE-PROTOCOL.md` from section 2.5 | `azlin-contract` (azul), `azlin-proto` | - |
| S6 | Native protocol server and client on plain noq with per-core endpoints; the AZP2 header and randomness check (`not_sealed`); the bindings expose only sealed operations | `s3d/native/`, `azlin-client` | S5 |
| S7 | Modes a, b, c, direct and hedged reads, the selection rule; the `ec` layout shared | `s3d/ingest.rs`, `datapath.rs`, `azlin-client` | S6 |
| S8 | Bootstrap and first contact: DNS, signed seed list, profiles and anchors, `azlin://` connection strings, the storage picker in the apps, credentialed map, cache, fallback name, AzCtl's DNS step | `azlin-proto` map, `s3d/map.rs`, `azlin-client`, `azctl` | S6 |
| S9 | **Registry and session plane** (old NF8 + NF20 merged): the registry tables in `meta.db`, the metadata group's credential key, refresh, lockdown, signed credentials and per-connection registry checks, entitlement submission, member assertions, `log_appended` | `s3d/meta`, `s3d/raft`, `azlin-token` split, `azlin-client` | S4, S5, S6 |
| S10 | WireGuard: `init/wg.rs`, keys from the node seed, overlay addresses in the map, admin and cluster on `wg0`; Raft and the cluster RPCs moved from the public TCP+mTLS port into `wg0` as framed RPC over TCP without TLS, in three traffic classes (control, rpc, bulk) with paced bulk, the `prio` qdisc, WAN Raft timers, MTU 1420 and MSS clamping; the ML-KEM-1024 PSK exchange per peer pair over `wg-kx`, services gated on the installed PSK; GotaTun in AzCtl | `azinit`, `azlin-proto`, `apps/azctl` | S1 |
| S11 | The gate and CID steering: CID generators, XDP checks, reuseport program, userspace fallback, Retry under load, tier-2 budgets | `azlin-xdp*`, `s3d/native`, `azlin-client` | S3, S6 |
| S12 | Join code and approval (the push design, 2.2): `node.json` with the join code and its sources (the kernel line `azlin.node=` and `azlin.ip/gw/dns`, the typed metadata services EC2, Hetzner Cloud, OpenStack, GCP, Azure, the `AZLINESP` volume, `fw_cfg`; no URL), the status line with the check code, its QR code and the connection string, the join code and the `fleet` token in `node.json`, join requests and answers in `fleet`, `azctl server join-code` (`--kernel-line`, `--file`, `--user-data`), `azctl server approve` (storage; voter eligibility) and `reject`, the check by console code or by the provider's address, batch approval, approval before burn-in, burn-in notifications per disk, token-permission checks at boot, schema migration by each database's writer, membership epochs signed only by the map key, disk states and voter choice through the metadata group, `azctl cluster create`, `azctl meta recover` | `azlin-proto`, `azinit`, `azctl` | S4, S8, S9 |
| S13 | Payments and Cloudflare removal from the storage layer: the payments service (`pay.azlin.io`: return pages, card fields, webhooks; blind tokens; entitlement submission; store purchases through StoreKit and Play Billing verified and turned into entitlements, no purchase screen on phones for other clusters), the `prices` verb, the shop screen in AzDrive and the rest of the token server's HTTP removed; watcher rules on the leader, `azctl ping` and the health prober; `workers.rs` moved to a shared crate | `azlin-token`, `azctl`, `azinit` | S9 |
| S14 | Content: AZL2 (synthetic nonce), AZP2, pointer v2 (signed), chunk index, client prune, `object_delete`; amends D17, D18 | `azul-storage`, `azcloud-kit`, `azlin-client`, `s3d` | S9 |
| S15 | Keys: member keys, group keys, envelope v2 with signer, authorized epochs, `reg_wrap`, hardware binding key | `azul-storage`, `s3d` | S9 |
| S16 | Sync and sharing: `head_set`, `watch` (its delivery: S33), `log_append`/`log_get`, links (5.12: every option, link credentials, `link_login` with OPAQUE under the account's own setup and guesses counted at the first message, the `drive.azlin.io` URL with the cluster hint, "Only this person can open it", opens counted after the human step, the daily cap per public link, access approval, paired requests, comment logs, the open log), requests (AZD2), grants and space chains | `azul-storage`, `s3d`, `azlin-client` | S14, S15 |
| S17 | Teams: the team log's ops, roles and scopes, policies with inheritance, quorum, passkey assertions, holds (48 h), threshold escrow (alg 7) with two people per opening and the key agent checking the IdP's ID token, delegations, `app:` ops, app principals, attested release (alg 6, stub); the seal key for `sealed` fields; the inviter's fingerprint check; a fresh signed head before any wrap | `azlin-proto`, `s3d`, `azul-storage` | S15, S16 |
| S19 | `node_stats` (network, CPU, disk), rollups, fair share above 80 %, the four alerts, network headroom in the capacity gate | `s3d/status.rs`, `azlin-xdp`, alerts, `azctl` | S3, S4, S6 |
| S28 | Alert delivery: the health prober (`azctl watch`: ping, read pages, deliver), AzCtl desktop notifications, AzCtl phone push through the push relay with operator-encrypted payloads and the prober heartbeat; the AzCtl mobile layout | `azctl`, `apps/azctl`, push relay | S19, S13 |
| S20 | Data-path optimizations of 2.8, each behind a switch | client and node | S7, S11 |
| S24 | Storage classes: `k + m` per class in the map, the node-run re-encode job, the scheme recorded per pack, verbs carrying k and m, the k + 1 ack rule, the throttled re-encode job, `azctl map class` | `azlin-proto` placement, `s3d`, `azlin-client`, `azctl` | S7, S9 |
| S25 | Region replication: region-to-region anchors, `replicate_stream`, async and sync modes, lag metric, `space_promote`, bucket moves through it | `s3d`, `azlin-proto`, `azctl` | S16, S24 |
| S26 | Garbage: per-PG delete queues and tombstones, the weekly Bloom sweep, orphaned sessions, compaction | `s3d`, `azlin-proto` | S9, S14 |
| S27 | Growth drills: VMs with injected latency, 1 -> 3 servers -> 3 datacenters × 2 -> 3 × 3; a datacenter down (substitutes) and back; a server replaced; the bytes moved within 10 % of what `azctl map plan` says | `local/`, `azctl` testing | S12, S24 |
| S39 | Home self-hosting (2.21): AzCtl's "Add a home server" (the USB stick with the ISO and `node.json`, the cluster in one step, disk selection, the invite QR); the node's disk listing and mDNS announcement until approval; the admin port open only to the AzCtl key from `node.json`; the `single`, `mirror` and `small` classes and the ack without parity; the `node-local` control plane and its move before a second server; `require_offsite`; the relaxed home admission; the `home-x86` profile; port mapping on by default, with carrier-grade NAT detected and shown; Bonjour on Apple and the multicast entitlement; the recovery kit in the one step; the home acceptance test in QEMU | `azinit`, `azlin-proto`, `azctl`, `apps/azctl`, AzDrive | S4, S10, S12, S24 |
| S31 | Simulation and fuzzing (1.4 rules 1-3): the disk interface as the simulation seam; the store's fault layer inside the deterministic simulation (torn, short and misdirected writes, lying flushes, sector errors, bit flips, a crash at every crash point, restarts with and without disks); the client library against the node in the simulator; fuzz targets for `azlin/1`, the map, the team log and the event derivation | `azctl` testing (`sim.rs`), `s3d/store`, `fuzz/`, `azlin-proto` | S6 |
| S32 | Limits, error classes and the node's I/O structure (1.4 rules 4-6, 10; 2.5, 2.8, 2.15): the limits in `node_config` and `hello` with a refusal at each; flow-control windows that grow with a transfer and shrink when idle, the node-wide connection-buffer budget, few connection IDs per connection; UDP socket buffers and their sysctls set by init; buffer pools allocated at start on the shard path; the disk actor with its own reader threads (no shared blocking pool) and deficit round robin over accounts; fixed pools for index and SQLite work; DNS refreshed on a fixed interval; status classes in contract 4 and one retry loop in the client | `s3d`, `azlin-proto`, `azlin-client` | S5, S6 |
| S33 | Events and push (5.13): event derivation from Raft entries; the feed from the voters over `wg0`; home nodes by rendezvous hash with a backup; subscription levels; the resume index and ring; range reconciliation on `resync`; per-(space, kind) coalescing and priorities; the push relay with the `alert` and `background` kinds; the apps' notification extensions with their own device sub-keys (5.3) and measured memory; cursors per (group, group epoch, index) | `s3d`, `azlin-proto`, `azlin-client`, push relay, azul apps | S9, S16 |
| S34 | Metadata group growth (2.4): batching into one entry and one transaction, filled round robin over accounts; reads from replicas (`lagging`); several groups, with group 0's cluster-wide tables, per-group delete queues and the union Bloom sweep; `azctl account move`; each group's headroom on the capacity page | `s3d/meta`, `s3d/raft`, `azlin-proto`, `azctl` | S9, S26 |
| S21 | The relay (3.7): QUIC packets in over WebSocket and CONNECT-UDP, out over UDP only to the nodes of signed maps; the verbs allowed before a credential and their budget per relay; deployed as the bridge of `drive.azlin.io` on Fly.io (6.11) and as the company relay (O1) | new crate | S6, S11 |
| S22 | Lab image line, flood generator, chaos fault classes, scanner checks, benchmark harness | `image/`, `local/`, `azctl` testing | S2, S11 |
| S23 | In-kernel QUIC research branch | `kernel/` patch, lab line only | S22, last |
| S37 | Fair use (3.8): the water-filling fair share per account on each node's link (download pacing, upload credit), plan weights in the price table, the monthly download floor, the leader's and the disks' round robin over accounts checked under L1 and L11 | `s3d`, `azlin-proto`, `azctl` | S9, S19, S32 |
| S38 | Capacity forecasts (4.3): daily points per resource, 7- and 28-day trends, lead times from the provider types (delivery, notice period, ordering API), `capacity-plan`, `capacity-order` and `capacity-surplus`, orders prepared through provider APIs and approved with Touch ID, the capacity page's curves | `s3d` watcher, `azctl`, `apps/azctl` | S12, S19 |
| S36 | Load and noisy-neighbour tests (12): `azctl test load` on the client library, with mix files, the tenant profiles and the neighbours L1-L10; one scale factor for links, disks and rates; QEMU disk throttling and the fault layer's HDD model; shaped links per tenant group; the relative pass rules, memory and queue tracking, and the report; the same mixes in the simulation and, at full rate, in the lab and on the stage-0 server | `azctl` testing (`load.rs`, `soak.rs`), `s3d/store` faults, `local/` | S6, S31, S32 |
| S35 | QUIC between nodes, the measured alternative to WireGuard (3.6): a prototype of node-to-node and admin traffic on noq with raw-key TLS from the map, the hybrid key exchange and a congestion controller per traffic class; the performance and operation measurements of 3.6 against S10; the external security review; the decision (O17) | lab line, `s3d`, `azlin-proto` | S10, S22 |
| S40 | Metadata group safety (2.4): the leader's dry run of each batch and `bad_request` for a failing request; the crash-loop detector naming the entry; `azctl meta skip`; the leader's time stamp bounded by its steady clock and the voters' median, the Roughtime check, destructive time steps agreed by a majority; the poison entry, a skip and a clock jump as simulation faults | `s3d/meta`, `s3d/raft`, `azinit`, `azctl` | S9, S31 |
| S41 | Pages and crash evidence (2.3, 4.1): `ping`'s two levels; the tick entry; the prober's `service-lost` rules; the replicated page outbox; the probers watching each other; the legal-address alert in AzCtl; the crash ring on the first data disk, pstore capture, the "diagnose" boot entry | `s3d`, `azinit`, `azctl`, `apps/azctl` | S13, S28, S40 |
| S42 | Cluster versions and keys (2.4, 2.11, 2.19, 2.20): `cluster_version` and `placement_version` in the map, finalize, rollback only before it; the groups' identity keys certifying credential keys; the cluster root and the recovery kit at `cluster create`, `map=` as the root's hash; the payments key's shares; approvals as sealed records through the cluster; projects in AzCtl (switcher, project-named Touch ID prompts, one alert list); the lone-server rule and the repair-epoch exemption | `azlin-proto`, `s3d`, `azctl`, `apps/azctl` | S9, S12 |
| S43 | Restores and replicas (2.10, 2.17): the signed restore record re-anchoring every position, devices sending again, the payments service re-submitting entitlements; the registry segment in region replication and in the cold archive; a promotion with the home region off; incremental off-site snapshots; the off-site copy as segment files with an index, in separate boxes | `s3d`, `azlin-proto`, `azlin-client`, `azctl` | S25, S33 |
| S44 | Ceilings (2.5, 2.15, 2.16): a disk's refusal of a filter or batch above 1 % of its live bytes, with `gc-refused`; the week's quarantine kept by compaction; the per-account cap on uncompacted append-log bytes, counted in the quota | `s3d/store`, `s3d/meta`, `azctl` | S26 |
| S45 | The transparency log and signed operator rows (2.20, 4.1): every release appended, witnessed checkpoints, inclusion proofs checked by nodes, AzWorkspace and the apps; phone activation of Workers and the browser bundle; operator-signed link blocks, bans, holds and revocations, the mass-revocation alert; quota rows on change, at most hourly | `azctl`, `azinit`, `azlin-proto`, `s3d` | S12, S13 |
| S47 | Privilege-escalation tests (12, E1-E10): the reference model of the team log's permission check, the recovery-path matrix, the token-validation negatives, the restore and fork cases, fuzz targets for the commands before sign-in and for AzCtl's parsers, the replica-lag and refresh-race scenarios | `azctl` testing, `fuzz/`, `azlin-proto`, `s3d` | S31, S9, S17 |
| S48 | Updates that survive a compromised owner (2.20): the waiting period, independent rebuilds, revocation by the offline key, the phone apps' self-check against the log, the service-worker pin and the browser extension, the Workers' gated updates | `azctl`, azul's updater, `drive.azlin.io`, AzWorkspace | S45, D59 |
| S46 | Reports and erasure (3.9, 5.17): the sealed reports into the operator's reports space, AzCtl's Reports page and `azctl account content`, the automatic pause and `links_disabled`, statements of reasons in the inbox, blocking members; `account_delete` with the cool-off, the seal-key shredding, the deletion journal replayed after restores; the Privacy screen's metadata export | `s3d`, `azlin-proto`, `azctl`, `apps/azctl` | S16, S17 |

### 11.2 table: phase 2 build units A1-A19 (id, unit, depends on)
(also in bullets in architecture.md: id, name and dependencies only)

| Id | Unit | Depends on |
|---|---|---|
| A1 | The service core pattern: ports (SQL, clock, random, HTTP, crypto, signer), `worker` and `native` adapters, the conformance suite against `workerd`, native and Wasmtime | - |
| A2 | Meet service in Rust: public and org mode, member-assertion checks, client-side participant verification, per-room keys, node-id tickets, keyed rate limits, no chat tables, signed releases | A1, S9 |
| A3 | Mail ingress: the Rust core (routing, AZD2 sealing, per-mailbox requests), the Worker (`#[event(email)]`), `azlin-deliver` (MTA hook, LMTP), the admin API with member assertions | A1, S16 |
| A4 | Mail sending relay: Cloudflare Email Service path and Stalwart submission, member-assertion auth, From checks, DKIM in the relay, compliance journal | A1, S9 |
| A5 | Identity service: OIDC, SAML, SCIM server, attestations, `delegate`, proposals; the conformance matrix against every provider | A1, S17 |
| A6 | Directory sync agent (LDAP/AD, Google Directory, Keycloak pull) | A5 |
| A7 | Key agent: escrow share holder, automatic checks, rotation, leaver processing, attested release; HSM/KMS/Vault ports | S17 |
| A8 | Chat: conversation spaces, append-log records, signatures, peer delivery and presence; migration of AzMeet chat | S16, A2 |
| A9 | Recordings, transcripts and summaries from the owner's device into meetings spaces; the summary mail through the sending relay | A2, A4 |
| A10 | Calendar on spaces: team and resource calendars, signed bookings, availability spaces, iMIP through the relay, the outbox file | S16, A4 |
| A11 | AzMail's bridge (6.12), part of AzMail on the desktop: IMAP, SMTP submission, POP3, CalDAV, CardDAV on 127.0.0.1; a password per mail program, the Host check, no CORS; OpenPGP and S/MIME on send and receive for the connected programs | A16 |
| A12 | Optional Stalwart mailbox mode for phones (labelled not end to end) | A3 |
| A13 | On-device intelligence (6.7) | S14 |
| A14 | `drive.azlin.io` and `mail.azlin.io` (6.11, 6.3), once azul's wasm build lands: AzDrive and AzMail built with azul's wasm target; the browser ports (the WebSocket bridge, passkey PRF keys, OPFS, File System Access); QR sign-in, new identities with WebCrypto, the recovery key at signup, the checkout in the browser; the report dialog, streamed video and audio, no active content; the pure-Rust ML-KEM provider and the per-target test; the Fly.io server with the bridge (S21); the reproducible bundle with SRI and CSP, activated by the phone and in the transparency log | S16, S21, S45, azul's wasm build |
| A15 | E-invoices (8.5): embedded files with `/AF` and PDF/A-3b in printpdf, the `einvoice` crate (EN 16931; ZUGFeRD / Factur-X; XRechnung), veraPDF, KoSIT and Mustang in CI, AzDrive's invoice rendering, `azctl money` reading suppliers' e-invoices | - |
| A16 | Mail security (6.3): OpenPGP with rPGP and S/MIME in AzMail (a key per address, Autocrypt, WKD and DNS publishing, key discovery, the encrypt, send or ask rules, "Send securely anyway"); the relay's send limits and burst hold; the business default (Stalwart or an SMTP relay provider); `discard` and `tempFailOnError` in `azlin-deliver`; the Worker's temporary failure and its recurring test | A3, A4 |
| A18 | Footholds (6.12): the child process for C-backed decoders, the decoder limits, EFAIL-safe rendering, remote images fetched by the ingress, signed-version checks and their banner, the local phishing check, the banner for code from new collaborators, inactive hooks and folder-open tasks, run-with-a-prompt, confirmations for app links and invites, message requests and no link previews; in AzDrive, AzMail, AzChat and the mail ingress | A3, A16, S14 |
| A19 | ShareDot pages (6.13): the page format and the sandbox (Wasmer on desktop, the opaque-origin iframe in the browser, WebKit on iOS), grants per page, the page's table from its log, hosts with sealed secrets, the templates (Form, Wiki, Table, Blog, WordPress), static publishing through the customer's domain | S16, A14, W13 |
| A17 | Direct calls (6.4): candidate addresses through the meet service in memory only, IPv6 first, the simultaneous open, routing through a participant, the "no direct call" message, the notice that participants see each other's addresses; the check of relay-less iroh hole punching | A2 |

### 11.3 table: phase 3 build units W1-W16 (id, unit, depends on)
(also in bullets in architecture.md: id, name and dependencies only)

| Id | Unit | Depends on |
|---|---|---|
| W1 | App shell (azul), step engine (plan, apply, verify, resume), keychain handling of tokens | - |
| W2 | Cloudflare provider: webview sign-up and sign-in, guided domain purchase, the scoped token, zones and DNS, Worker deploys from signed releases (the shared `workers.rs`) | W1, S13 |
| W3 | Mail via Worker: ingress and sending relay deploy, routing, mailbox requests, mail DNS, the end-to-end check | W2, A3, A4 |
| W4 | Mail via server: SSH and cloud-VM targets, the Stalwart installer, `azlin-deliver`, guided port-25 and PTR steps | W1, A3, A4 |
| W5 | Discovery: `_azlin` record, profiles and anchors in `azcloud-kit` for every app | S8 |
| W6 | Management: people, groups, spaces, mail, meet and chat, security, billing; offboarding (7.11) | S17, W5 |
| W7 | Enterprise policies: MDM-managed settings in AzWorkspace and every app; workspace policies in setup | W1, S17 |
| W8 | Meetings step: deploy the meet service in org mode, the access-rule screens | W2, A2 |
| W9 | Identity step: deploy the identity service, guided IdP app registration, SCIM token, sync-agent install | W2, A5, A6 |
| W10 | Key agent and relay installs over SSH | W4, A7, S21 |
| W11 | The acceptance test (8.6) | all |
| W13 | White label (8.7): the "Your domain, our storage" flow, the branded wasm front ends, the bridge on the customer's Fly.io or VM, the short-link service with its database (also installable alone) | W2, A14, S21 |
| W14 | Moving in and leaving (8.3, 8.5): import of Takeout, Microsoft and Drive, Dropbox and OneDrive exports (mbox, ics, vcf, folders); the OAuth verification started early; "export everything, decrypted"; the published format specification and the reader CLI | W1, S16 |
| W16 | The customer's domain (6.12): the Cloudflare token behind a biometric, the zone compared at every run, alerts on changes AzWorkspace did not make | W2, W15 |
| W15 | Cloudflare account safety and several workspaces (8.3, 8.5): the token-template URL and the account-owned token, a second super administrator, the exported zone and routing, the "Cloudflare locked" runbook; the workspace switcher | W2 |

### 12 table: the three places of the load and noisy-neighbour tests (where, what it proves, scale)
(also in bullets in architecture.md)

| Where | What it proves | Scale |
|---|---|---|
| the deterministic simulation (S31) | the logic at full size: 100,000 devices, wake-up storms, the metadata group's batching, event fan-out, every fairness decision | full counts, simulated time: a day in minutes |
| the local stack: the real image in QEMU VMs (a small preset on the Mac; more VMs on the Linux machine with KVM) | the image itself under a tenant mix: queueing, fairness, limits, memory, nothing lost | every rate scaled by one factor (1/50 **est.**); counts as large as memory allows |
| the lab's two 10G machines, then the stage-0 server before launch | the absolute numbers: CPU per Gbit, the real HDDs, the real link | full rate, with load from two rented 10 Gbit/s machines for a day |

### 12 table: the noisy neighbours L1-L12 (what each presses on)
(also in bullets in architecture.md)

  | # | Neighbour | What it presses on |
  |---|---|---|
  | L1 | a backup tenant uploading at line rate | links and disks: the fair share above 80 % (4.3), the per-account disk queues (2.15) |
  | L2 | 20,000 small files in one commit | the leader's batches: round robin over accounts (2.4) |
  | L3 | a storm of `head_get` and lists | reads from replicas (2.4) |
  | L4 | a chat bot appending as fast as it can | the leader's round robin over accounts (2.4) |
  | L5 | a mass delete | the delete throttle per account (D42) |
  | L6 | 50,000 devices waking at once | handshake budgets and Retry (3.5), `resync` and reconciliation (5.13) |
  | L7 | a hot public link | read hotspots on one stripe's disks, hedged reads (2.7) |
  | L8 | a disk dying during L1 | repair within its budget while users stay served (2.13) |
  | L9 | a flood from strangers (S22's generator) | the gate and the XDP drops (3.5) |
  | L10 | many clients that open streams and read slowly | streams and bytes in flight per connection, and the node's connection-buffer budget (2.5) |
  | L11 | one account uploading 500 GB at line rate while 1,000 small accounts work | alone it gets the whole link; under congestion it is slowed first, and only as much as the others need (3.8) |
  | L12 | a month of growth compressed into hours | the forecasts and their alerts, up and down (4.3) |

### 12 table: the privilege-escalation checks E1-E10 (where the server decides, what must hold, how it is tested)
(also in bullets in architecture.md)

| # | Where the server decides | What must hold | How it is tested |
|---|---|---|---|
| E1 | the team log's permission check: roles, scopes, group inheritance, delegations, quorum (5.9, 7.2) | no entry is accepted unless its signer may sign it; a quorum counts distinct people, never one person's devices | one pure function, checked against a separate reference model on random sequences of ops, group moves and delegations; devices run their own check, and the test runs both |
| E2 | recovery and enrollment: the paper code, two contacts, QR enrollment, escrow opening, the key agent's approvals, enrollment by admins (7.4, 7.5) | no key is released before its wait ends on any path; every device sees every request, and whoever stands higher can stop it | every path tried with the hold not elapsed, a clock that jumps (refused by the Roughtime check), a veto, a lost notice |
| E3 | the key agent's check of the identity provider's token (7.3, 7.6) | only a valid token for the right user opens a share | negative cases on top of A5's conformance matrix: wrong issuer or audience, expired, a reused nonce, `alg: none`, key rollover, a confused `kid` |
| E4 | restore announcements (2.17, 5.13) | devices accept going back only through a restore signed by the map key | an announcement signed by the group alone, a replayed old one, one older than a device's newest head |
| E5 | commands before sign-in: `hello`, `ping`, `link_resolve`, `link_login`, `request_upload`, enrollment, `session_refresh` (2.5) | nothing beyond the command's own effect; limits hold | a fuzz target per command and state-machine tests: guesses counted at the first message, upload caps, enrollment steps out of order, a proof that was made for another connection |
| E6 | AzCtl reading `fleet`, `tele`, `bulk`, provider answers and QR codes (6.12) | hostile rows cannot crash, mislead or reach the signing prompt | fuzzed parsers; display tests with control characters, bidirectional overrides and huge strings |
| E7 | revocation on replicas (2.4) | a revoked device gets no answer once the lag bound has passed | a replica held behind in the simulation forwards access checks instead of answering |
| E8 | refresh races between the app and its extensions (5.3) | each of them gets its credential, and none ends another; a device that was taken out gets none | concurrent refreshes from the app, the notification and File Provider extensions in the simulation |
| E9 | maps, voters and endpoints documents (2.11, 2.4, 4.2) | two versions with one number and different content raise an alarm and neither wins; only eligible servers vote | forked epochs, a promotion of a server not in `meta_eligible`, replayed and forked endpoints documents, each checked on every node |
| E10 | names and bytes from other people on the client (6.10, 6.12) | nothing is written outside the synced folder; decoders stay inside their limits | the sync scenarios S1-S8 and a fuzz target per decoder with time and memory limits |

### 14 table: the decision register entries referenced by this document (D1-D73)
| # | Decision |
|---|---|
| D1 | The image is stateless; all state lives on the data disks, in the metadata group and in the control databases |
| D2 | One image per architecture (`generic-x86-v1`, `generic-arm64-v80`) carrying every hardware profile of its architecture; a profile is captured from the real machine |
| D4 | No RAID; erasure coding across the failure domain the map's rule names (4+2 by default, configurable per storage class, 2.10); 4 MiB packs, 16,384 placement groups |
| D5 | Upgrades: signed kexec driven from the control plane, with automatic rollback; every release passes the end-to-end suites |
| D8 | One XFS per disk; append-only volume files hold every shard |
| D12 | CPU mitigations stay on everywhere; a guard test refuses `mitigations=off` |
| D17 | Compression and encryption on the client only: whole-file transforms, then compression, then encryption (amended by 5.7: content-defined chunks with per-space keys) |
| D18 | Each space holds an encrypted metadata repository (a write-ahead log updated by compare-and-swap); its CAS is `head_set` and devices learn of changes through `watch` |
| D25 | A device holds no secret of the storage: it signs with its own key and gets short-lived credentials, which every node verifies (amended by 2.4: credentials signed by the metadata group, grants checked in the registry) |
| D28 | The quota counts stored (compressed) bytes, so compression benefits the customer |
| D29 | No on-call: only loss of redundancy pages, plus `service-lost` (a cluster that stops serving without losing redundancy) and mail to the legal address on the Impressum (3.9, 4.1); everything else waits for the daily report |
| D30 | Uploads, deletes and copies can be cancelled at any time; unfinished data becomes garbage at once and is never visible |
| D34 | Releases are signed: CI builds unsigned, the owner's computer reproduces, signs and uploads them, and a paired phone approves before one goes live |
| D36 | A DNS or edge outage must not stop storage: clients cache node addresses, nodes resolve with fallbacks |
| D37 | Payer and account are unlinkable: blind period tokens, payer data (`biz`) and account data (`accounts`) kept apart |
| D38 | Deleted and overwritten data stay recoverable for 14 days |
| D39 | Keychain hardening on the client: an Azlin-only service, device-only items ("after first unlock, this device only" on phones), no plaintext fallback; a synced passkey never enrolls a device (6.11) |
| D40 | One signing chain for everything shipped; the release key stays on the owner's computer; a manifest is signed and expires |
| D42 | Guards against a hacked user: ransomware-like bursts pause the client, nodes throttle deletes per account, many deletions at once need a yes (5.9). How long a way back waits is fixed and no rule of the account (7.5) |
| D43 | Bad updates are survivable: staged rollouts halt on error signals, formats are versioned, fixes go forward, never a downgrade; automatic rollback only before a finalize raises the cluster version (2.20) |
| D44 | Chaos testing is part of every release: faults against fixed invariants, random schedules, deterministic simulation |
| D46 | Environments `trial` and `live` (and the local `dev`), each with its own databases and keys, chosen by `azctl --env` |
| D48 | Deletes have a cool-off: hidden for 72 hours, restorable, purged after the retention period |
| D50 | The business database has fields for every legal process (content reports, authority requests, chargebacks, returns), none linking payers to accounts |
| D51 | Recovery without security questions: at least two independent methods per account |
| D58 | Retention: 14 days free, 60 and 90 days as an add-on, a year and more in cold storage |
| D59 | Every build runs locally first; an image is signed only when the local build of the tag gives CI's bytes |
| D26 | Node secrets stay sealed to their nodes; back-office secrets live in an age-encrypted git repository that nodes never read |
| D60 | The release key is in the owner's Keychain, never in CI or the secrets repository; building works offline |
| D63 | One protocol, `azlin/1` over UDP; no TCP listener, S3 or HTTP surface on storage nodes (2.5, 3.1) |
| D64 | Rollout is the ISO plus `node.json`; a server is trusted only after the operator's approval (2.2) |
| D65 | Clients reach a cluster through `storage.azlin.io` or an `azlin://` string; anchors per profile (2.3) |
| D66 | Sessions run in the metadata group; the payments service signs entitlements (2.4) |
| D67 | Eight control databases, one writer each; no node writes operator or payment data (4.1) |
| D68 | BPF in production for XDP and reuseport steering; only PID 1 loads programs; unprivileged BPF off (3.4) |
| D69 | io_uring where it measures better; no kTLS, because nodes have no TLS over TCP (2.8, 3.1) |
| D70 | WireGuard for operator admin and node-to-node only; inside it no second TLS; ML-KEM preshared keys (3.6) |
| D71 | The software DDoS floor: default drop, untracked QUIC port, keyed first-packet gate, no replies to strangers (3) |
| D72 | No Cloudflare in the storage layer (9.1) |
| D73 | Build first, measure at the end; every optimization behind a switch (2.8, 12) |
