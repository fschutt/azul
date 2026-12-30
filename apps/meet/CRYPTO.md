# AzMeet: keys, encryption and what the meeting server sees

AzMeet's rooms (meetings and chat rooms) are end-to-end encrypted. The `meet` Worker (azul-apps
`cf-workers/meet`) mints rooms, keeps the members' public records, the sealed copies of the room
keys and the chat history as ciphertext, and hands out the iroh tickets that start a call. It never
holds a key that opens any of it. The iroh relay forwards QUIC packets it cannot read. This file is
the design; `src/crypto.rs` implements the primitives, `src/chatroom.rs` the rules, and the Worker
checks the signatures it can check (`cf-workers/meet/src/auth.js`).

Sections 1 to 11 describe version 1, which a device still reads. Section 12 describes version 2,
which a device writes: keys of suite 3 (`azlin-crypto`), signature sets and 256-bit safety codes.
Where the two differ, section 12 says so.

## 1. Threat model

| Party | Trusted with | Not trusted with |
|---|---|---|
| The `meet` Worker and its database (Turso / sqld), and whoever runs or breaks into it | availability: it may drop, delay or withhold anything | reading messages or names, adding a member, swapping a member's keys or iroh ticket, posting as a member |
| The iroh relay (`--relay`) | forwarding packets | reading or changing them (iroh's QUIC is TLS 1.3 between the two endpoints' keys) |
| The network | nothing | everything above |
| A person with the room's **link** | joining the room (as in every meeting app: the link is the invitation) | reading what was written before they joined |
| A person with only the room's **code** | asking to join ("knocking"); a member must let them in | anything else |
| A member's device | everything of the epochs it was a member in | messages written after it left |

Out of scope: a compromised member device (it reads what its member reads), traffic analysis
beyond what section 9 lists, and the user's own files (section 8).

## 2. Notation

- `H` is SHA-256; `HKDF(ikm, salt, info)` is HKDF-SHA256 (RFC 5869) giving 32 bytes.
- `sign(sk, m)` is Ed25519 (RFC 8032) over the UTF-8 bytes of the canonical string `m`;
  `verify` uses `verify_strict` (no malleable signatures).
- `seal(k, n, p, a)` is XChaCha20-Poly1305 with key `k`, 24-byte nonce `n`, associated data `a`;
  every nonce is 24 random bytes from the OS (`getrandom`).
- `hex` is lower-case hex; `b64` is standard base64 with padding (RFC 4648 section 4).
- A **canonical string** is lines joined by `\n`: the first line is a label `azmeet/v1/<what>`, the
  others are hex, base64, base32 ids, decimal integers or a URL path - never a newline. Every
  signature and every associated data in this file is one; nothing is JSON-canonicalised.
- The **id alphabet** is lower-case Crockford base32, `0123456789abcdefghjkmnpqrstvwxyz`.

## 3. The device identity

Every installation of AzMeet is a **device** with one long-term secret, the 32-byte `seed`
(random, `getrandom`). It lives in the OS keyring (Keychain, Credential Manager, libsecret,
KeyStore - azul's `CallbackInfo::keyring_*`, the way AzMail keeps its passwords) under the name
`AzMeet/identity`, as `{"format":"azmeet-identity","version":1,"seed":"<b64>"}`. Everything else
is derived from it:

```text
sign_sk = Ed25519 key from HKDF(seed, "azmeet/v1/identity", "ed25519")
dh_sk   = X25519 key  from HKDF(seed, "azmeet/v1/identity", "x25519")
local   =               HKDF(seed, "azmeet/v1/identity", "local")
device  = hex(sign_pk)     (64 characters: the device's id everywhere)
dh      = hex(dh_pk)
```

- A run whose keyring answers `NotFound` makes a new seed and stores it. One whose keyring is
  unavailable (or refuses) runs with a seed that lives only until it quits, and says so.
- Headless runs (`AZ_BACKEND=headless`) get azul's in-memory keyring: a new device every start.
  `--identity-file <path>` keeps the same JSON in a file (created with mode 0600) instead of the
  keyring - for tests and unattended machines; it is never the default, and only the typed switch
  does it, not an environment variable.
- `local` seals the secrets AzMeet keeps in its files (section 8).

### Safety codes

A device's **safety code** is 20 digits derived from its two public keys:

```text
d = H("azmeet/v1/safety\n" || sign_pk || dh_pk)            (raw key bytes after the label)
code = for i in 0..4: (big-endian 40-bit number d[5i .. 5i+5]) mod 100000, as 5 digits
       joined by spaces: "05881 39114 50072 66310"
```

The people list shows each member's code, the room view shows "Your safety code". Two people
compare the code one of them sees for the other with the code the other sees as their own (read
out on the call, or side by side), then mark the device **verified**; the mark is kept locally by
device id, so it holds in every room. A device whose keys change is a new device with a new code,
unverified. 20 digits are about 66 bits: forging a device with someone's code means about 2^66 key
generations.

## 4. Rooms, links and the invite secret

AzMeet mints a room itself: the room id (26 random characters of the id alphabet, 130 bits) and
the **invite secret** `s` (52 characters, 260 bits; a link made before has 26, which still opens).
The room is registered with the Worker by
`POST /rooms {room, invite_key, kind, starts_at, ends_at}` (the Worker's "links made offline"
path, which AzCalendar uses too). The link is

```text
azlin://meet/<room>#<s>
```

The fragment never reaches the Worker: AzMeet never sends it, and a browser never sends a URL
fragment either. From `s`:

```text
invite_sk  = Ed25519 key from HKDF(s, "azmeet/v1/invite", "sign\n" + room)
invite_key = hex(invite_pk)                     (registered with the room; public)
link_key   =               HKDF(s, "azmeet/v1/invite", "names\n" + room)
proof(device, dh) = sign(invite_sk, "azmeet/v1/proof\n{room}\n{device}\n{dh}")
```

- A **proof** shows that a device holds the link. The Worker checks it against the registered
  `invite_key` before it lists the device as a member; every member checks it again.
- Joining with a link, AzMeet derives `invite_key` from `s` and refuses a room whose registered
  key differs ("the meeting server sent a room that does not match this link").
- `link_key` encrypts display names (section 5): every link holder reads them, the Worker does not.
- The short **code** (`xq4-8kd-2nm`) is the Worker's alias of the room id; it carries no secret.
  Joining with it is a **knock** (section 6). Joining by code trusts the Worker to send the person
  to the right room until they compare safety codes; joining by link does not.
- **AzCalendar** makes meeting links the same way, offline: a room id and an invite secret for an
  event, the link with the secret kept in the event (and its `.ics`), the room registered with
  `invite_key` once a meeting server answers. The derivation of `invite_sk` lives in
  `src/invite.rs`, which AzCalendar includes by path and `crypto::Invite` uses too (both pin the
  Worker's vector). A Worker that already holds the room under another key answers with that one,
  and AzMeet refuses to join the link: a squatted room id fails closed.
- Rooms registered without an `invite_key` (by an AzMeet or AzCalendar from before) are not
  joined: AzMeet says the room is not end-to-end encrypted.

## 5. Members

A device joins a room with `PUT /rooms/<room>/members/<device>`:

```json
{"dh": "<hex>", "sealed_name": "<b64>", "name": null, "ts": 1760000000000,
 "proof": "<hex>", "sig": "<hex>"}
```

```text
sealed_name = b64(nonce || seal(link_key, nonce, name, "azmeet/v1/name\n{room}\n{device}"))
sig         = sign(sign_sk, "azmeet/v1/member\n{room}\n{device}\n{dh}\n{sealed_name}\n{name}\n{ts}")
```

(`{sealed_name}` and `{name}` are empty where the field is null.) A member's record binds its X25519
key and its name to its device key; the Worker cannot change one without breaking the signature.
A member is **accepted** by the others when its record's `sig` verifies, its `proof` verifies against
the room's `invite_key`, and it is not a device they saw leave since (section 7).

## 6. Knocking and letting someone in

Without the invite secret a device can only knock: the same `PUT` with `name` in plain text (the
Worker keeps only a valid, short name), `sealed_name` and `proof` null. Members see "Cleo asks to
join" with Cleo's safety code and an **Admit** button:

```text
POST /rooms/<room>/members/<device>/admit   {"admission": "<hex>"}
admission = sign(admitter_sk, "azmeet/v1/admit\n{room}\n{device}\n{dh}")
```

The Worker lists the device as a member once an accepted member (one with a proof) admitted it;
the others accept the admission when the admitter is an accepted member with a proof. The admitter
makes a new room key at once (section 7), sealed to everyone including the newcomer; the newcomer's
copy carries the invite secret, so it now holds the link: it registers again with a proof and a
sealed name, and from then on it is a member like every other.

## 7. Room keys and rotation

A **room key** `k` is 32 random bytes. Its id is `key_id = hex(H("azmeet/v1/key-id\n" || k))[..32]`
(the first 16 bytes), so whoever opens a copy can check it got the key the sender committed to.
Keys are ordered by `(epoch, key_id)`; the epoch is one more than the highest the sender knows in
the room. A sender publishes a key with

```json
POST /rooms/<room>/keys
{"key_id": "<hex>", "epoch": 3, "members": ["<device>", ...], "sig": "<hex>",
 "envelopes": [{"recipient": "<device>", "sealed": "<b64>"}, ...]}
```

```text
sig = sign(sender_sk, "azmeet/v1/key\n{room}\n{key_id}\n{epoch}\n{members, sorted, joined by ','}")
For each recipient r with X25519 key dh_r (from r's accepted record):
  e_sk random; e_pk = X25519 public of e_sk;  shared = X25519(e_sk, dh_r)  (refused if all zero)
  wrap   = HKDF(shared, e_pk || dh_r, "azmeet/v1/seal\n{room}\n{key_id}\n{r}")
  sealed = b64(e_pk || nonce || seal(wrap, nonce, k || s,
                    "azmeet/v1/seal\n{room}\n{key_id}\n{epoch}\n{sender}\n{r}"))
```

`members` is exactly the set the key was sealed to: every holder knows who else holds it. A
recipient keeps a key when the record's sender is an accepted member, `sig` verifies, it is listed
in `members`, its copy opens, and `key_id` matches the opened key.

**Rotation rule** (every member applies it; no coordinator): let `current` be the accepted members,
and `newest` the held key with the highest `(epoch, key_id)`. Before sending a message, and right
after admitting a knock, a member whose `newest` is missing or whose `newest.members != current`
makes a new key sealed to `current`, and sends with it.

- **Someone leaves** (`DELETE /rooms/<room>/members/<device>`, signed by that device): the next
  message from anyone who knows of it is under a new key the leaver has no copy of. A device learns
  of it from the service, also by the refusal of a message under the old key (below). While every
  member it knows is connected it asks only about once an hour, and when its person writes and the
  last answer is older than a minute. Every message written in the minute after an answer can still
  go to the connected members under the old key, without the service. An app that leaves closes its connections, and then one of the
  others asks and tells the rest (section 10). Messages written after that
  are unreadable to it, even if it kept every byte the Worker ever sent.
- **Someone joins**: the next message is under a key that includes them; what stands in the log
  before they joined stays unreadable to them. "A message is readable by the members at the time it
  was sent" - the same rule as Signal's groups. That time is the message's place in the log.
- Two members rotating at once make two keys of one epoch; both are sealed to the same members, and
  every sender moves to the higher `key_id`. Nothing needs to agree first.
- A device that saw another leave keeps that departure (with the time of the leave it saw) and
  refuses a record of that device older than it: the Worker cannot quietly bring back a member
  that left, to the members that saw it go. It can still hide a departure from a member that never
  saw it - there is no consistent signed roster (an MLS-style group would add one; section 11).

**The service takes a message only under a key for the members of that moment.** A sender may not
have heard yet that somebody joined or left. So the Worker compares, in the statement that puts the
message into the log, the devices of the key's record with the members it lists. When they differ it
answers `409 members_changed` and keeps nothing. The app reads the members again, checks their
records as always, makes a key for the accepted ones and posts the message under the id it has.

- What is in the log is never sealed again: a second post of the same id gets the number and the key
  id of the first. When no answer came, the app posts the same record again. After a restart it no
  longer has that record: it posts the message under a key for the members of today, and gives the
  other members no copy before the service has answered. A copy sealed later would open for whoever
  joined meanwhile. The Worker does get that copy, so a Worker that works together with a newcomer
  can open a message that was written before that one joined and was not confirmed when the app
  ended, however long ago.
- From a refusal until the room itself has read the new list of members, nothing is sealed, the
  refused record is handed to nobody, and no message counts as delivered to everybody.
- The Worker cannot check the ML-DSA half of a signature, the apps do. A device that is listed and
  not accepted gets no key. The post names it with the reason (`refused`), so that it does not stop
  the room: every member is in the key or in `refused`, never in both. The app shows it in the list
  of members.
- The app takes the Worker's list only as the question whom to check. A device without a valid record
  gets no key, whatever the Worker lists.
- After five refusals (at once, then after 1, 2 and 4 seconds) the message stands as not sent, with
  the reason and a button to send it again. It stays on the device's disk.
- A member that another one does not accept finds out. While a sender does not accept somebody, its
  messages go into the log even when all the others have confirmed them, except one that is too large
  for the log. The one that is left out reads there a message from after it had joined, under a key
  that names no copy for it. Its window names the sender, with the beginning of its device id, and
  offers to register again. The line goes with the next message of that sender it can read. A device
  whose own listed record does not verify, or that is not listed any more, says that too.
- A copy of a key that does not open can be the doing of the member who made the key or of the
  Worker. The device blames nobody: it counts the message as damaged and, unless a newer key for the
  members of now comes within a short wait, makes one, which the others use from then on. The wait is
  up to 60 ms for each member and another one for each device, so that not everybody makes a key.
- A Worker that keeps back a copy of a key, or spoils its signature, looks to that device like a
  member that left it out: the window then names the sender, who did nothing.
- A list with a lower `members_rev` than one read before changes nothing. When the room's own
  question brings one, the Worker was set back to an earlier day: the next answer counts, and the log
  is read once more from its beginning.
- A new key has an epoch of at most 1000 above the highest the Worker has.
- Not covered: a Worker that says it took a message and does not deliver it. An own message counts as
  sent by the Worker's answer, or when it is read back from the log with this device's signature.
- Not covered: somebody with the link who joins and leaves without pause, from many addresses. Then
  messages stand as not sent. A member can post one key after another whose copies do not open: the
  messages under each are lost for the members concerned until they have made a new one. The way out
  of both is a new room.
- Not covered: a message that every connected member confirmed goes to no log. When somebody joined
  at the service in the minute before, and the sender's app had not heard of it, that message stays
  closed for them. In a room whose chat travels over the peers alone (`chat: "peers"`) there is no log
  and no such check: a message is sealed for the members the sender's app knew.

## 8. Messages, and what stays on the device

```json
POST /rooms/<room>/messages
{"id": "<32 hex>", "key_id": "<hex>", "body": "<b64>", "sig": "<hex>",
 "refused": [{"device": "<hex>", "reason": "bad_signature"}, ...]}
```

```text
plain = {"text": ..., "name": <sender's name>, "ts": <ms>} as JSON, padded with spaces to a
        multiple of 128 bytes (lengths show only in 128-byte steps)
body  = b64(nonce || seal(k, nonce, plain, "azmeet/v1/msg\n{room}\n{id}\n{key_id}\n{sender}"))
sig   = sign(sender_sk, "azmeet/v1/msg\n{room}\n{id}\n{key_id}\n{hex(H(body))}")
```

`H(body)` is over the base64 text as sent. The Worker checks `sig` against the poster (only a
listed member posts) and keeps the message; readers check it again, check that the sender is in
the key's `members`, and open it. A message with a key the reader does not hold yet waits for the
next sync; one that fails a check is dropped and counted ("1 message could not be read").

A message goes to the members that are connected, over their connections, and to the Worker only
for a member that is not connected or does not confirm it within four seconds. A device confirms a
message to its author (`ChatGot`), and to the Worker with its next signed `POST /sync` (`stored`),
only once it is in its own file. The Worker deletes a message when every member has said so. A
message is known by its id and its sender: a member that reuses the id of another one's message
does not hide it, and the Worker refuses the second sender (`409 id_taken`).

On the device:

- The keyring holds the seed (section 3); nothing else secret is stored in the clear.
- `meet/rooms.json` (the data tree, azlin-appkit's data root) lists this device's rooms: id, code,
  kind, server, times, the last message read (unread counts), and the invite secret sealed with
  `local` (`seal(local, nonce, s, "azmeet/v1/local\n{room}")`). A different device (a new seed)
  cannot open them and asks for the link again.
- `meet/<room>/chat.jsonl` and `meeting.json` are the meeting's record in the user's own storage
  (the folder per meeting the storage ruling asks for): plain text, as a mail client keeps mail.
  They are the user's files, synced by the user's drive; whether the drive encrypts them is the
  drive's design, not this file's.

## 9. What the Worker's database shows

| Table | Columns | To an attacker with the database |
|---|---|---|
| `room` | id, code, `invite_key`, kind, times, expiry, `members_rev`, `rev` | that a room exists, when, its public invite key, how often something changed |
| `member` | room, device, dh, `sealed_name`, knock `name`, proof, sig, admission, joined / left times, `stored_seq` | the device keys in each room, when they joined and left; a knocker's typed name; up to which message each device has the room on its own disk |
| `room_key` | room, key_id, epoch, sender, members, sig | who rotated when, and which devices hold which epoch |
| `key_envelope` | room, key_id, recipient, sealed | ciphertext |
| `message` | room, seq, id, sender, key_id, body, sig, times | who posted when, sizes in 128-byte steps; the body is ciphertext. Only messages some member has not stored yet |
| `peer` | room, node_id, ticket, device, sig, name, times | iroh endpoint ids and tickets (the endpoints' addresses and relay), who is in a call, when each device asked last. `name` is "Guest" or a pseudonym |
| `rate` | hashed client IP buckets | request counts, not addresses |

Not in it: any message text, any member's name, the invite secret or the link key, any room key.
The E2E script (`scripts/azmeet_e2e.py`, phase `crypto`) reads every table of the local database
and fails if a message text or a member's name shows up anywhere, also inside any base64.

## 10. Calls

iroh already encrypts every connection between two endpoints; the risk was the Worker handing
out someone else's ticket (a man in the middle). Announcements are signed now:

```text
POST /rooms/<room>/peers {node_id, ticket, name: "", device, sig}
sig = sign(sign_sk, "azmeet/v3/peer\n{server}\n{room}\n{node_id}\n{ticket}")
```

`server` is the host of the meeting server, with its port when that is not the usual one, as the server is
called in the request (`meet.azlin.io`). An invitation can name any server. The one it names gets a signature
that is for itself: it cannot list the device in a room of another server with it. The members check the
signature with the host of the server on which they are in the room.

A peer is dialed, and an incoming connection kept, only for a node id whose record a member's
device signed. A connection that arrives before its record waits (no media) until the next read
of the peers list confirms it, and is dropped if it is not confirmed within a few reads. Media of
rooms above the mesh cap passes through other members (`routes.rs`); they are members of the room.

Outside a call an endpoint stays listed for up to two and a half hours after its last request, also
when the app was closed. The whole list goes only to a member that signs its request; everybody
else who knows the room's number reads the endpoints of the last five minutes, and of the others in the
call only the device key and "Guest" or the pseudonym: that they are there, without a ticket. AzMeet
shows them by the names of the members and never dials them.

Among the connected devices of a room exactly one asks the Worker (`azlin-room-core`, `duty.rs`):
the one with the lowest device id, those on battery last, the same rule on every device. Every 20
seconds, and when something changed, each device tells the others over their connections how it asks,
how old its last answers are, the count of member changes, names (hashes) of messages the Worker had
for it, and in a call a hash of who is listed. None of it is believed: it can only make a device ask
the Worker itself, and members, admissions, keys and messages are checked as ever. A member with a
changed app can claim to ask and say nothing. That delays what only the Worker knows (a knock,
somebody who left, a message of a member nobody can reach) until another device looks by itself: each
one does every 55 minutes, in a call every 10 to 40, each at its own time, and tells the others.

A device in a call that does not ask is listed for up to 45 minutes after its last request, also when
its app crashed. "Leave" takes it off at once.

The pseudonym (24 hex digits, `alias` in `POST /sync`) lets the members of an AzChat conversation
know who is in its voice channel. It is made with the room's secret, so the Worker cannot tell
whose it is. The signature does not cover it: it says who somebody claims to be.

`POST /sync` tells the Worker whether the window is in front. From the pauses between the requests
it can tell roughly when the person last wrote something, and AzMeet lists its endpoint only in the
room on the screen and in the call.

## 11. Signed requests (what the Worker checks)

Every request that changes something carries

```text
x-azmeet-device: <device>
x-azmeet-ts:     <milliseconds since 1970>
x-azmeet-sig:    hex(sign(sign_sk, "azmeet/v2/request\n{server}\n{METHOD}\n{path}\n{ts}\n{hex(H(body bytes))}"))
```

`{server}` is the host of the meeting server, as in an announcement (section 10): a server that an
invitation names cannot pass a request on to another one. The body of a `/sync` that lists an endpoint
names it too (`host`). `{path}` starts at `/rooms`, or is `/sync` (a proxy may mount the Worker under another path). The Worker refuses a
timestamp more than five minutes off, a signature that does not verify, and a device that may not
do the request: only a device changes or deletes its own record and its own peer records, only a
listed member admits, posts keys, posts messages or announces itself in a call. A leave is refused
when it is older than the device's last join (a replayed leave cannot remove a member who came
back).

## 12. Version 2: keys of suite 3

Version 2 moves every key and every signature that a device checks to suite 3 of `azlin-crypto`
(`libs/crypto`, the one crypto crate). `src/strong.rs` has the constructions and
`src/limits.rs` the sizes. A device of version 1 is refused with a clear answer. It is not
downgraded to.

### Keys

The seed is the one of version 1, kept in the keyring as the same 94-byte JSON. An older program
reads that file as before. Nothing else is stored.

```text
sign_sk = Ed25519 key from HKDF(seed, "azmeet/v1/identity", "ed25519")     (as version 1: the device id stays)
pq_seed = kdf("azmeet/v2/identity/ml-dsa-87-seed", seed)                   (32 bytes)
kem_seed = kdf("azmeet/v2/identity/kem-seed", seed)                        (32 bytes)
sig keys = sign_sk with the ML-DSA-87 key of pq_seed                       (signature suite 3)
kem keys = P-384 with ML-KEM-1024 from kem_seed                            (KEM suite 3)
device   = hex(sign_pk)                                                    (unchanged)
```

`kdf` is `azul_crypto::kdf::kdf`, HKDF-SHA-512 with a context label. The X25519 key and the
`local` key of version 1 are still derived, because a device reads old records and old files.

### The roster

A member record has `kem` and `sig_pk` in place of `dh`.

| Field | What it is | Size |
|---|---|---|
| `kem` | the KEM bundle: P-384 point (97) and ML-KEM-1024 key (1,568) | 1,665 bytes, 2,220 base64 characters |
| `sig_pk` | the signature key bundle: Ed25519 (32) and ML-DSA-87 (2,592) | 2,624 bytes, 3,500 base64 characters |
| `sig` | the composite signature, `<Ed25519 in hex>.<signature set in base64>` | 128 + 1 + about 6,400 characters |

The Ed25519 part of `sig_pk` must be the `device`. A device keeps the keys it first showed: a
record of the same device with another `kem` or `sig_pk`, or one that drops them, is refused. A
record of version 1 for that device is refused too.

### Signatures

Every signature a device checks is a signature set of `azul_crypto::sig`: Ed25519 and ML-DSA-87
over the same text, both of which must verify. The set's domain is the first line of the text, its
label. The texts are the ones of version 1 with the label `azmeet/v2/...` and with the KEM and
signature key bundles where version 1 had `dh`:

```text
azmeet/v2/member   room, device, kem, sig_pk, sealed_name, name, ts
azmeet/v2/proof    room, device, kem, sig_pk          (signed by the invite key, Ed25519 only)
azmeet/v2/admit    room, device, kem, sig_pk
azmeet/v2/key      room, key_id, epoch, members (sorted, comma-joined)
azmeet/v2/msg      room, id, key_id, SHA-256 hex of the base64 body
azmeet/v3/msg      room, id, key_id, SHA-384 hex of the base64 body
azmeet/v3/peer     server, room, node_id, ticket
```

The text of a message has two versions (CRYPTO-D1-7). Version 3 hashes the body with SHA-384, the
hash of the strong suite. Version 2 hashed it with SHA-256. A device always reads both: it checks
the set over the text of version 3 first, then over the text of version 2. A device signs over
version 3 only when the service says it checks it. The sync answer carries `message_texts`, the
list of versions the Worker checks, `[2, 3]` once it is deployed. A service from before has no such
field, and the device signs over version 2. A newer app therefore works with an older Worker, and
the owner's deploy of the Worker needs no moment at which the app breaks. The Worker accepts both
versions, version 3 first. The signed request of section 11 is not a message and stays on SHA-256.
The bare Ed25519 part before the dot is a signature of the same text. **The Worker checks only that
part**, as access control: Cloudflare's WebCrypto has no ML-DSA. The Worker also checks that the
Ed25519 part of `sig_pk` is the device. The set after the dot is what the other devices check. A
device never accepts the bare part from a member that has signature keys of suite 3. So a Worker
that is broken into can withhold a record, but it cannot forge one that a device reads.

The signed request of section 11 stays as it is: it is access control between a device and the
Worker, Ed25519 only, and it is not a record any other device reads.

### Sealed copies of a room key

Each member gets its own envelope: `azul_crypto::seal::seal_to` with the policy `strongest`, which
is P-384 and ML-KEM-1024 followed by XChaCha20-Poly1305. The plaintext is the room key and the
invite secret, as in version 1. The context is `azmeet/v2/seal`, room, key id, epoch, sender and
recipient, so a copy cannot be moved to another key, epoch, sender or recipient. An envelope is
1,817 bytes with a secret of 52 characters (1,791 with one of 26), 2,424 base64 characters. A
device of version 2 also opens a copy of version 1 that an older device sealed to it before.

A new key is sealed off the thread that draws the window (CRYPTO-43c). Sealing one copy takes a few
milliseconds, so a room of 100 members takes a few hundred. The room draws the key, signs the
key's record and notes the key as the one in flight (`ChatRoom::next_work` with `defer`). It gives
the app a `KeyJob`. The thread that sends the request seals the copies and signs the request for
the body it made (`KeyJob::build`, `Identity::request_signer`). The answer is taken as before.

### The safety code

The code is 256 bits shown as 52 characters of the id alphabet in 13 groups of four:
`000g 40r4 0m30 e209 185g r38e 1w81 24gk 2gah c5rr 34d1 p70x 3rfg`. It is the first 32 bytes of
the SHA-384 identifier hash (`HashRole::Id`) of `azmeet/v2/safety\n`, the signature key bundle and
the KEM bundle. Both bundles are in it, so a change to either key changes the code. People compare
it as before, by reading it out or side by side. Version 1 showed 20 digits, about 66 bits.

The window shows the code in blocks (CRYPTO-43e). Every group of four is a block of its own, set in
a monospace face, that is never broken and can be selected. The blocks wrap as a row of boxes does,
so a line ends on a group boundary and nothing runs over the edge of a phone's width (412 dp). A
test checks the arithmetic (`code_blocks.rs`).

### The safety words of a direct call

Two people who call each other directly compare 16 words of a table of 256 words: 128 bits
(CRYPTO-43d). Fewer words are too little against a person who generates keys until the words fit:
four of them take 65,000 tries. The words are the first 16 bytes of the SHA-384
identifier hash of `azmeet/v2/direct-call\n`, the lower endpoint id, a new line, the higher id and
a new line (ids in lower case). The same two ids give the same words on both sides, whoever calls.
The words show in four blocks of four words, as the safety code shows in groups.

The words belong to two people. In a call of three, Ada has other words with Ben than with Carl,
and the list of people shows the words with each of them. The words with Ben say nothing about
Carl, whom Ben brought in: Ada compares hers with Carl, in the call. The same words on both screens
show that nobody stands between the two. They do not show who the other one is: Dora has the same
words as Ada on her screen too when she calls herself Carl. The voice shows it. A name proves
nothing, whoever says it. Everybody chooses their own, so two people with the same name are shown
with a part of their endpoint id.

Every call shows all sixteen, and nothing that the other side sends changes that. If it could,
somebody between two callers would tell both that he shows four words, and find two keys that give
the same four. The messages of a direct call have one version (`direct::DIRECT_VERSION`). A message
of another version, or one that does not read, ends the call, and the window says that the other
AzMeet is a different version.

### The invite secret is 260 bits

The room id is 26 characters of the id alphabet, 130 bits, as in version 1. A new invite secret is
52 characters of the same alphabet, 260 bits, from the system's random source (CRYPTO-D1-16). The
secret used to be 130 bits (26 characters). That was a decision for version 2, and it is reversed.

- A link made before has a secret of 26 characters. It still opens. `invite::is_secret` takes both
  lengths, and no program makes a secret of 26 characters any more. The sealed copies of a room key
  carry the secret of their room, so an old room keeps its old secret.
- Against a quantum search 260 bits cost about 2^130 sequential steps. That is out of reach for
  the life of a link, and no longer a thing to argue about.
- A longer secret makes the link longer: 26 characters of the room and 52 of the secret. It is
  pasted or put in a QR code. People do not read it out. The safety code and the safety words are
  what people read out.
- A program that is older than this change reads a link with a secret of 52 characters as a link
  without a secret, and knocks. It does not join a wrong room.
- The secret only opens the names (XChaCha20-Poly1305 under a key from HKDF) and signs the proof
  that a device holds the link. The service never sees it. It sees the public invite key. The
  service does not check the length of anything of the fragment.
- The proof is an Ed25519 signature of the invite key, so the service can check it. A computer that
  could break Ed25519 could derive the invite key's private half from the public one the service
  holds, and pose as a holder of the link. That is the one place where version 2 is not
  post-quantum. It is access control at the service and at the devices, not confidentiality: the
  messages stay sealed to suite 3. It ends when the service can check a post-quantum signature. The
  trigger is a service platform with ML-DSA, or the room service moving off Cloudflare Workers. The
  measurement for that is in "A post-quantum proof at the Worker" below.

### A post-quantum proof at the Worker

The question (CRYPTO-43b) is whether the room Worker can check a signature set of suite 3, so that
the proof of the link and the messages would not rest on Ed25519 alone. The answer is yes. The
crate `libs/room-wasm` (package `azlin-room-wasm`) is a `wasm32-unknown-unknown` module of the technique of
`azlin-drop-wasm`. It exports `az_alloc`, `az_free` and `az_verify_set`, and it imports nothing.
`az_verify_set` takes the key bundle, the domain, the text and the set, and it answers 1 only when
both Ed25519 and ML-DSA-87 verify. The measurement ran on the runner with Node 22 (V8 12.4):

| What | Number |
|---|---|
| module | 171,752 bytes (61,319 gzip, 48,887 brotli) |
| compile, once per isolate | 38.5 ms |
| instantiate | 0.05 ms |
| the very first check of the very first instance | 19.5 ms (V8 compiles lazily) |
| the first check of a new instance | 1.9 ms on average |
| a later check of one instance | 1.09 ms on average |
| a broken set | 0.65 ms |
| memory | 1.2 MB |
| WebCrypto Ed25519 import and verify, for comparison | 0.26 ms |

The free plan of Workers allows 10 ms of CPU for a request and 3 MB for the script. The module is
far inside both. A check costs about 1.1 ms, so a request that checks one set is fine. The first
check in a fresh isolate costs about 19 ms, over the 10 ms: warm the instance up in the global scope
of the Worker, where a start is not billed as a request. The numbers are Node's. They must be
measured again on a real deployment.

What is not done: the Worker does not call the module yet. A proof of the link by a set needs a
suite 3 key bundle that every holder of the link derives from the secret, a `pq.js` in the Worker,
a migration of the stored invite key, a switch that is set with the deploy (like `REQUIRE_KEM`),
and Worker tests. The old Ed25519 proof stays accepted until every client sends the new one. The
Worker's code is in a private repository and the deploy is the owner's step.

### Sizes and limits

| What | Number |
|---|---|
| a sealed field (a sealed name, a sealed copy) | 4,096 characters (was 1,024) |
| members in a room | 100 (was 50), a setting |
| body of a member record, an admission, an announcement | 32 KiB (was 4 KiB) |
| body of a message request | 32 KiB (was 16 KiB) |
| body of a key upload | 1 MiB (was 64 KiB) |
| the identity secret in the keyring | 94 bytes, unchanged |

A key upload holds one envelope for each member, about 2,600 bytes each with the recipient and the
member list. 100 members are about 260 KB. A read of the roster for 100 members is about 1.3 MB,
because every record carries its bundles and its set. A message is a sealed body of at most 8,192
characters and a signature of about 6,500, so about 15 KB.

The Worker's members are one storage row each. The Worker refuses a request over a limit with the
status 413 and the number in `limit`, and a join into a full room with 409 `room_full` and the
number. A room view (`sync`) carries a `limits` object with the numbers, so a device never builds a
request the service would refuse and names the number in its notice. `src/limits.rs` holds the
defaults, which are the same as the Worker's defaults. The Worker's settings raise them
(`cf-workers/meet/README.md`).

### The wire

The chat's wire version is 6 (`chatroom::WIRE_VERSION_V2`), and the iroh protocol name is
`azmeet/6`. A device of version 2 tells the service its wire version when it registers. The service
setting `REQUIRE_KEM` makes the service refuse a record that has no `kem` with 426
`upgrade_required`. A device of version 2 reads records of version 1 as known members that it does
not seal to, so an old room still opens its history. A device of version 1 does not read version 2.
A device of version 2 that meets a service from before suite 3 (it answers `invalid_dh`) stops with a
notice that the service is too old. It does not ask again.

### What replaced what

Nothing in shipped code makes a version 1 identity or a version 1 copy of a room key, except the
two places that the source gate `azmeet_v1_gate` lists. The primitive crates (`ed25519-dalek`,
`x25519-dalek`, `chacha20poly1305`, `hkdf`, `sha2`) are not dependencies of `azlin-room-core` any
more. What it still needs of them comes from `azul_crypto::compat`, the fixed-protocol reader.

## 13. Limits and what is not done

- **Multi-device**: each device is a member of its own, with its own safety code; a person's
  laptop and phone are two members, each verified once. A new device reads from the moment it
  joins. Linking devices (cross-signing, handing over history keys) is not done.
- **No forward secrecy inside an epoch**: a room key is used until the members change; a device
  key stolen later opens every message of the epochs that device held (a per-message ratchet, as
  Megolm's, would narrow it).
- **No removal**: a member leaves on its own; nobody can remove another, and a person who keeps the
  link can join again (and is seen joining). Removing someone needs a new invite secret (a new
  link) and a signed ban list; both are open (`../../azul-apps/planning/core/meet.md`).
- **No consistent roster**: the Worker can withhold a departure from a member that never saw it
  (section 7), or withhold anything else - an availability attack, not a confidentiality one.
- **Knock names** are plain text: a knocker has no key the members could read it with.
- **Who passes media on is trusted**: in a call of more than four people a few participants pass on the
  sound and pictures of others. Only the peer that the routing plan names for a person is believed
  (`forwarding::passes_on`), and in a call where everyone is connected to everyone nobody is. But a
  frame has no signature of the person it comes from, so a participant who passes it on can change
  it. A signature over the frames of each second by the device key would close that.
- **The landing page** (`https://<worker>/rooms/<room>`) does not carry the fragment over into its
  "Open in AzMeet" link yet; opening it there is a knock.

## 14. Versions

Every label of version 1 is `azmeet/v1/...`. Version 2 labels are `azmeet/v2/...`. A change to any
construction above gets a new label, and the iroh protocol name moves with the wire. `azmeet/4` is
the chat leaving the iroh connections for the Worker. `azmeet/5` is the chat's history lists.
`azmeet/6` is version 2 of the keys and records (section 12). The name `azmeet/5` was already in
use, and a test pins the chat's wire version 5, so version 2 is 6.
