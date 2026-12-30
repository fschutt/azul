#!/usr/bin/env python3
"""A meetings service for tests that keeps the rules of the real one, in memory.

AzMeet's meetings service is a small Worker (`meet`, outside this repository). A proof run on a
runner has no copy of it, so this is the same HTTP API written from the API of the Worker as
`apps/meet/CRYPTO.md` and the client (`apps/meet/src/service.rs`,
`chatroom.rs`) state it: rooms and their short codes, the peers of a call with their signed iroh
tickets and their expiry, the members of an encrypted room with their signed records, knocks and
admissions, the sealed room keys, the sealed messages, the one-read `sync` of a room and `POST /sync`,
the held request for all rooms of an app. Like the Worker it
stores records it cannot read and checks the signatures it can check (every request that changes
something is signed by a device, every record carries its own signature): `cryptography` verifies
Ed25519 where it is installed (`pip install cryptography`), and without it nothing is verified and
`/__standin/stats` says so. It is no replacement for the Worker: it has no rate limits, no landing
page, no sweep and no database, and a proof against it says only what the client does against the
API as written down.

Version 2 of the records (`apps/meet/CRYPTO.md`, section 12): a member record carries `kem` and
`sig_pk` (suite 3 bundles) in place of `dh`, and every signature a device makes is `<Ed25519 hex>.<signature
set base64>`. Like the Worker, the stand-in checks the Ed25519 part only, as access control, and says so.
Records of version 1 are taken too unless the stand-in is started with `--require-kem` (the Worker's
`REQUIRE_KEM`), which answers them with 426 `upgrade_required`.

With `--no-sync` it answers `POST /sync` with 404, as a service from before that route: the apps then ask
room by room.

    python3 scripts/meet_standin.py [--host 0.0.0.0] [--port 8790] [--peer-ttl 120] [--log requests.jsonl]

`GET /__standin/stats` answers the requests counted per route and whether signatures are checked.
"""

import argparse
import base64
import hashlib
import http.server
import json
import random
import re
import sys
import threading
import time
import urllib.parse

try:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
except ImportError:  # the run says it verifies nothing
    Ed25519PublicKey = None

ROOM_ID_RE = re.compile(r"^[0-9a-hjkmnp-tv-z]{26}$")
HEX64_RE = re.compile(r"^[0-9a-f]{64}$")
NODE_ID_RE = re.compile(r"^[0-9a-z]{32,128}$")
TICKET_RE = re.compile(r"^[\x21-\x7e]+$")
HEX128_RE = re.compile(r"^[0-9a-f]{128}$")
CODE_ALPHABET = "23456789abcdefghjkmnpqrstuvwxyz"
REQUEST_SKEW_MS = 300_000
MAX_PEERS = 50
# The Worker's defaults (cf-workers/meet/src/handler.js, DEFAULTS), the numbers of libs/room-core/src/limits.rs.
MAX_MEMBERS = 100
MAX_BODY_BYTES = 32 * 1024
MAX_KEY_BODY_BYTES = 1024 * 1024
MAX_MESSAGE_BODY_BYTES = 32 * 1024
# The only name an announcement in an encrypted room keeps: a pseudonym (AzChat's voice channels).
ALIAS_RE = re.compile(r"^[0-9a-f]{24}$")
MAX_SEALED_CHARS = 4096
# `POST /sync` (cf-workers/meet/src/watch.js)
MAX_SYNC_BODY_BYTES = 512 * 1024
MAX_WATCHED_ROOMS = 50
MAX_NEWS = 5
MAX_WAIT_SECONDS = 240
MAX_STAY_SECONDS = 10800
RECENT_MS = 300_000
HEARTBEAT_SECONDS = 15
# How often a held request looks again; the Worker looks every 2 s (window in front) or 15 s.
CHECK_SECONDS = 0.2
# The largest body of any route: the key upload.
MAX_BODY = MAX_KEY_BODY_BYTES
# The bundles of suite 3 in base64: the KEM bundle is 1,665 bytes, the signature key bundle 2,624.
KEM_CHARS = 2220
SIG_PK_CHARS = 3500
BASE64_RE = re.compile(r"^[A-Za-z0-9+/]+={0,2}$")


def verify(public_hex, sig_hex, text):
    """Whether `sig_hex` is `public_hex`'s Ed25519 signature of the UTF-8 bytes of `text`. True
    for everything where `cryptography` is not installed (the stats say so)."""
    if Ed25519PublicKey is None:
        return True
    try:
        Ed25519PublicKey.from_public_bytes(bytes.fromhex(public_hex)).verify(bytes.fromhex(sig_hex), text.encode("utf-8"))
        return True
    except Exception:  # a bad key, a bad signature, bad hex: all the same answer
        return False


def split_sig(sig):
    """The two parts of a composite signature of version 2, `<Ed25519 in hex>.<signature set in base64>`:
    (bare, set), or None for anything else. The stand-in reads only the bare part, as the Worker does."""
    bare, dot, rest = sig.partition(".")
    bare = bare.lower()
    if dot and HEX128_RE.match(bare) and len(rest) >= 4 and BASE64_RE.match(rest):
        return bare, rest
    return None


def verify_composite(public_hex, sig, text):
    """Whether the Ed25519 part of the composite `sig` is `public_hex`'s signature of `text`. The set after the dot
    is for the other devices: Cloudflare's WebCrypto has no ML-DSA, so the Worker, and this stand-in, cannot check it."""
    parts = split_sig(sig)
    return parts is not None and verify(public_hex, parts[0], text)


def keys_of(device, kem, sig_pk):
    """Raises the Worker's 400 unless `kem` and `sig_pk` are the bundles of suite 3 in base64 and the Ed25519 part of
    `sig_pk` is `device`."""
    if len(kem) != KEM_CHARS or not BASE64_RE.match(kem):
        raise Refuse(400, "invalid_kem", limit=KEM_CHARS)
    if len(sig_pk) != SIG_PK_CHARS or not BASE64_RE.match(sig_pk):
        raise Refuse(400, "invalid_sig_pk", limit=SIG_PK_CHARS)
    try:
        ed25519 = base64.b64decode(sig_pk, validate=True)[:32].hex()
    except ValueError:
        raise Refuse(400, "invalid_sig_pk")
    if ed25519 != device:
        raise Refuse(400, "invalid_sig_pk")


def member_input_v2(room, device, kem, sig_pk, sealed_name, name, ts):
    return "azmeet/v2/member\n%s\n%s\n%s\n%s\n%s\n%s\n%d" % (room, device, kem, sig_pk, sealed_name or "", name or "", ts)


def proof_input_v2(room, device, kem, sig_pk):
    return "azmeet/v2/proof\n%s\n%s\n%s\n%s" % (room, device, kem, sig_pk)


def admit_input_v2(room, device, kem, sig_pk):
    return "azmeet/v2/admit\n%s\n%s\n%s\n%s" % (room, device, kem, sig_pk)


def key_input_v2(room, key_id, epoch, members):
    return "azmeet/v2/key\n%s\n%s\n%d\n%s" % (room, key_id, epoch, ",".join(sorted(members)))


def message_input_v2(room, mid, key_id, body):
    return "azmeet/v2/msg\n%s\n%s\n%s\n%s" % (room, mid, key_id, hashlib.sha256(body.encode("utf-8")).hexdigest())


def request_input(server, method, path, ts, body):
    """What a request signs. `server`: the host of the service it is for, as the request names it."""
    return "azmeet/v2/request\n%s\n%s\n%s\n%d\n%s" % (server, method, path, ts, hashlib.sha256(body).hexdigest())


def member_input(room, device, dh, sealed_name, name, ts):
    return "azmeet/v1/member\n%s\n%s\n%s\n%s\n%s\n%d" % (room, device, dh, sealed_name or "", name or "", ts)


def proof_input(room, device, dh):
    return "azmeet/v1/proof\n%s\n%s\n%s" % (room, device, dh)


def admit_input(room, device, dh):
    return "azmeet/v1/admit\n%s\n%s\n%s" % (room, device, dh)


def key_input(room, key_id, epoch, members):
    return "azmeet/v1/key\n%s\n%s\n%d\n%s" % (room, key_id, epoch, ",".join(sorted(members)))


def message_input(room, mid, key_id, body):
    return "azmeet/v1/msg\n%s\n%s\n%s\n%s" % (room, mid, key_id, hashlib.sha256(body.encode("utf-8")).hexdigest())


def peer_input(server, room, node_id, ticket):
    """What an announcement signs. `server`: the host of the service it is for, as the request names it."""
    return "azmeet/v3/peer\n%s\n%s\n%s\n%s" % (server, room, node_id, ticket)


def iso(ms):
    return time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(ms / 1000)) + ".%03dZ" % (ms % 1000)


class Refuse(Exception):
    """An answer that is no success: the status and the error word the Worker uses."""

    def __init__(self, status, error, **extra):
        super().__init__(error)
        self.status = status
        self.body = dict(extra, error=error, message=error.replace("_", " "))


# Why an app does not accept a listed device as a member.
REFUSAL_REASONS = ("bad_signature", "old_record", "unreadable", "other_keys", "not_let_in", "other_version")


class Room:
    def __init__(self, room_id, code, invite_key, kind, starts_at, ends_at, now):
        self.id = room_id
        self.code = code
        self.invite_key = invite_key
        self.kind = kind
        self.starts_at = starts_at
        self.ends_at = ends_at
        self.created = now
        self.members_rev = 0
        self.members = {}
        self.keys = []
        self.envelopes = []
        self.messages = []
        self.peers = {}

    def json(self, origin, chat_over_peers=False):
        out = {
            "room": self.id, "code": self.code, "link": "azlin://meet/" + self.id,
            "url": "%s/rooms/%s" % (origin, self.id), "expires": iso(self.created + 24 * 3600 * 1000),
            "starts_at": self.starts_at, "ends_at": self.ends_at, "invite_key": self.invite_key, "kind": self.kind,
        }
        if chat_over_peers:
            out["chat"] = "peers"
        return out


class Service:
    def __init__(self, peer_ttl_seconds=120, log=None, require_kem=False, watch=True):
        self.lock = threading.Lock()
        # Whether it knows `POST /sync`; a service from before that route answers 404.
        self.watch = watch
        # The Worker's REQUIRE_KEM: refuse a member record of version 1 (no `kem`) with 426.
        self.require_kem = require_kem
        # The numbers the sync answer lists as `limits`, and the stand-in holds requests to.
        self.limits = {"members": MAX_MEMBERS, "key_body_bytes": MAX_KEY_BODY_BYTES, "body_bytes": MAX_BODY_BYTES,
                       "message_body_bytes": MAX_MESSAGE_BODY_BYTES, "sealed_chars": MAX_SEALED_CHARS}
        self.rooms = {}
        self.codes = {}
        self.seq = 0
        self.peer_ttl_ms = peer_ttl_seconds * 1000
        self.counts = {}
        # The Worker's CHAT_OVER_PEERS=1: the room's chat travels over the peers alone, a message post or read is refused (410) and a room says so.
        self.chat_over_peers = False
        self.log = log
        self.rng = random.Random()

    # ---- helpers ----

    def now(self):
        return int(time.time() * 1000)

    def code(self):
        while True:
            parts = ["".join(self.rng.choice(CODE_ALPHABET) for _ in range(3)) for _ in range(3)]
            code = "-".join(parts)
            if code not in self.codes:
                return code

    def room(self, key):
        key = key.lower()
        room = self.rooms.get(key) if ROOM_ID_RE.match(key) else self.codes.get(key)
        if room is None:
            raise Refuse(404, "not_found")
        return room

    def signer(self, method, path, headers, body, now):
        """The device that signed this request, else the Worker's 401."""
        device = (headers.get("x-azmeet-device") or "").lower()
        ts = headers.get("x-azmeet-ts")
        sig = (headers.get("x-azmeet-sig") or "").lower()
        if not device or not ts or not sig:
            raise Refuse(401, "unsigned")
        try:
            ts = int(ts)
        except ValueError:
            raise Refuse(401, "bad_signature")
        if abs(now - ts) > REQUEST_SKEW_MS:
            raise Refuse(401, "stale_request", now=now)
        if not HEX64_RE.match(device) or not HEX128_RE.match(sig) or not verify(device, sig, request_input(headers.get("host"), method, path, ts, body)):
            raise Refuse(401, "bad_signature")
        return device

    def member_of(self, room, device):
        member = room.members.get(device)
        if member is None or member["state"] != "member":
            raise Refuse(403, "not_a_member")
        return member

    def live_peers(self, room, now):
        room.peers = {n: p for n, p in room.peers.items() if p["expires"] > now}
        return room.peers

    # ---- routes ----

    def create_room(self, body, origin, now):
        body = body if isinstance(body, dict) else {}
        proposed = body.get("room")
        if proposed is not None:
            proposed = str(proposed).strip().lower()
            if not ROOM_ID_RE.match(proposed):
                raise Refuse(400, "invalid_room")
            if proposed in self.rooms:
                return 200, self.rooms[proposed].json(origin, self.chat_over_peers)
        invite = body.get("invite_key")
        if invite is not None:
            invite = str(invite).strip().lower()
            if not HEX64_RE.match(invite):
                raise Refuse(400, "invalid_invite_key")
        kind = body.get("kind", "meeting")
        if kind not in ("meeting", "chat"):
            raise Refuse(400, "invalid_kind")
        room_id = proposed or "".join(self.rng.choice("0123456789abcdefghjkmnpqrstvwxyz") for _ in range(26))
        room = Room(room_id, self.code(), invite, kind, body.get("starts_at"), body.get("ends_at"), now)
        self.rooms[room.id] = room
        self.codes[room.code] = room
        return 201, room.json(origin, self.chat_over_peers)

    def announce(self, key, body, headers, raw, path, now):
        room = self.room(key)
        if not isinstance(body, dict):
            raise Refuse(400, "invalid_body")
        node = str(body.get("node_id", "")).strip().lower()
        ticket = str(body.get("ticket", "")).strip()
        if not NODE_ID_RE.match(node):
            raise Refuse(400, "invalid_node_id")
        if len(ticket) > 2048 or not TICKET_RE.match(ticket):
            raise Refuse(400, "invalid_ticket")
        device, sig, name = None, None, str(body.get("name", ""))[:64]
        if room.invite_key:
            caller = self.signer("POST", path, headers, raw, now)
            device = str(body.get("device", "")).lower()
            if device != caller:
                raise Refuse(403, "not_your_record")
            sig = self.announcement_sig(headers.get("host"), room, device, node, ticket, body.get("sig", ""))
            name = self.alias_of(body.get("name"))
        chat_only = room.invite_key is not None and body.get("chat_only") is True
        expires = now + self.peer_ttl_ms
        self.seat(room, node, ticket, name, device, sig, chat_only, now, expires)
        return 200, {"ok": True, "room": room.id, "expires": iso(expires), "peer_ttl_seconds": self.peer_ttl_ms // 1000,
                     "starts_at": room.starts_at, "ends_at": room.ends_at}

    def alias_of(self, name):
        return name if isinstance(name, str) and ALIAS_RE.match(name) else "Guest"

    def announcement_sig(self, server, room, device, node, ticket, sig):
        """The signature of an announcement as it is kept, checked: a member signs the ticket of its own endpoint."""
        member = self.member_of(room, device)
        sig = str(sig)
        if member.get("kem"):
            # a device of version 2 signs with its set: the Ed25519 part is checked here
            if split_sig(sig) is None:
                raise Refuse(400, "invalid_sig")
            if not verify_composite(device, sig, peer_input(server, room.id, node, ticket)):
                raise Refuse(401, "bad_peer_signature")
        else:
            sig = sig.lower()
            if not HEX128_RE.match(sig):
                raise Refuse(400, "invalid_sig")
            if not verify(device, sig, peer_input(server, room.id, node, ticket)):
                raise Refuse(401, "bad_peer_signature")
        existing = room.peers.get(node)
        if existing and existing.get("device") and existing["device"] != device:
            raise Refuse(403, "not_your_record")
        return sig

    def seat(self, room, node, ticket, name, device, sig, chat_only, now, expires):
        peers = self.live_peers(room, now)
        if not chat_only and node not in peers and sum(1 for p in peers.values() if not p["chat_only"]) >= MAX_PEERS:
            raise Refuse(409, "room_full")
        room.peers[node] = {"node_id": node, "ticket": ticket, "name": name, "updated": now, "expires": expires,
                            "device": device, "sig": sig, "chat_only": chat_only}

    def peer_json(self, p):
        return {"node_id": p["node_id"], "ticket": p["ticket"], "name": p["name"], "updated": iso(p["updated"]),
                "device": p["device"], "sig": p["sig"], "chat_only": p["chat_only"]}

    def list_peers(self, key, query, now):
        room = self.room(key)
        except_node = (query.get("except", [""])[0] or "").strip().lower() or None
        # not signed: only who asked for something in the last minutes
        peers = [p for n, p in sorted(self.live_peers(room, now).items()) if n != except_node and now - p["updated"] < RECENT_MS]
        return 200, {"room": room.id, "peer_ttl_seconds": self.peer_ttl_ms // 1000, "peers": [self.peer_json(p) for p in peers]}

    def leave_peer(self, key, node, headers, raw, path, now):
        room = self.room(key)
        node = node.strip().lower()
        if not NODE_ID_RE.match(node):
            raise Refuse(400, "invalid_node_id")
        if room.invite_key:
            caller = self.signer("DELETE", path, headers, raw, now)
            existing = room.peers.get(node)
            if existing and existing.get("device") and existing["device"] != caller:
                raise Refuse(403, "not_your_record")
        removed = room.peers.pop(node, None) is not None
        return 200, {"ok": True, "room": room.id, "removed": removed}

    def member_json(self, device, row):
        out = {"device": device, "sealed_name": row["sealed_name"], "name": row["name"], "ts": row["ts"],
               "sig": row["sig"], "proof": row["proof"], "admitted_by": row["admitted_by"], "admission": row["admission"],
               "state": row["state"], "joined": iso(row["joined"])}
        out["dh"] = row["dh"]
        if row.get("kem"):
            out["kem"], out["sig_pk"] = row["kem"], row["sig_pk"]
        if row["state"] == "left" and row.get("left"):
            out["left"] = iso(row["left"])
        return out

    def members_of(self, room):
        # the Worker's order: by the time the device joined, then by device (the left ones by the time they left)
        live = [self.member_json(d, r) for d, r in sorted(room.members.items(), key=lambda kv: (kv[1]["joined"], kv[0])) if r["state"] != "left"]
        left = [self.member_json(d, r) for d, r in sorted(room.members.items(), key=lambda kv: (kv[1].get("left") or 0, kv[0])) if r["state"] == "left"]
        return live, left

    def list_members(self, key):
        room = self.room(key)
        live, left = self.members_of(room)
        return 200, {"room": room.id, "invite_key": room.invite_key, "members_rev": room.members_rev, "members": live, "left": left}

    def put_member(self, key, device, body, headers, raw, path, now):
        room = self.room(key)
        caller = self.signer("PUT", path, headers, raw, now)
        device = device.lower()
        if caller != device:
            raise Refuse(403, "not_your_record")
        if not isinstance(body, dict):
            raise Refuse(400, "invalid_body")
        kem = str(body.get("kem", ""))
        sig_pk = str(body.get("sig_pk", ""))
        dh = str(body.get("dh", "")).lower()
        ts = body.get("ts")
        sig = str(body.get("sig", ""))
        proof = body.get("proof")
        sealed_name = body.get("sealed_name")
        name = body.get("name")
        if not kem and self.require_kem:
            raise Refuse(426, "upgrade_required", wire=6)
        if kem:
            keys_of(device, kem, sig_pk)
        elif not HEX64_RE.match(dh):
            raise Refuse(400, "invalid_dh")
        if not isinstance(ts, int) or ts < 0:
            raise Refuse(400, "invalid_ts")
        if abs(now - ts) > REQUEST_SKEW_MS:
            raise Refuse(409, "stale_record", now=now)
        if isinstance(sealed_name, str) and len(sealed_name) > MAX_SEALED_CHARS:
            raise Refuse(400, "invalid_sealed_name", limit=MAX_SEALED_CHARS)
        if kem:
            if split_sig(sig) is None:
                raise Refuse(400, "invalid_sig")
            signed = verify_composite(device, sig, member_input_v2(room.id, device, kem, sig_pk, sealed_name, name, ts))
        else:
            if not HEX128_RE.match(sig):
                raise Refuse(400, "invalid_sig")
            signed = verify(device, sig, member_input(room.id, device, dh, sealed_name, name, ts))
        if proof is not None and not HEX128_RE.match(str(proof)):
            raise Refuse(400, "invalid_proof")
        if not signed:
            raise Refuse(401, "bad_record_signature")
        existing = room.members.get(device)
        if existing and ts <= existing["ts"]:
            raise Refuse(409, "stale_record")
        # a device keeps the keys it first showed
        if existing and existing.get("kem") and (existing["kem"] != kem or existing["sig_pk"] != sig_pk):
            raise Refuse(409, "keys_changed")
        if proof is not None:
            proof_text = proof_input_v2(room.id, device, kem, sig_pk) if kem else proof_input(room.id, device, dh)
            if not room.invite_key or not verify(room.invite_key, proof, proof_text):
                raise Refuse(403, "bad_proof")
            state = "member"
        else:
            state = "member" if existing and existing["state"] == "member" else "knocking"
        if (not existing or existing["state"] == "left") and sum(1 for r in room.members.values() if r["state"] != "left") >= self.limits["members"]:
            raise Refuse(409, "room_full", limit=self.limits["members"])
        row = {"dh": dh, "kem": kem, "sig_pk": sig_pk, "sealed_name": sealed_name, "name": name, "ts": ts, "sig": sig,
               "proof": proof, "admitted_by": None, "admission": None, "state": state,
               "joined": existing["joined"] if existing else now, "wire": body.get("wire"),
               "stored": existing.get("stored", 0) if existing else 0}
        if existing and existing["state"] == "member" and state == "member":
            row["admitted_by"], row["admission"] = existing["admitted_by"], existing["admission"]
        room.members[device] = row
        room.members_rev += 1
        return 200, {"ok": True, "room": room.id, "device": device, "state": state, "members_rev": room.members_rev}

    def delete_member(self, key, device, headers, raw, path, now):
        room = self.room(key)
        caller = self.signer("DELETE", path, headers, raw, now)
        device = device.lower()
        if caller != device:
            raise Refuse(403, "not_your_record")
        row = room.members.get(device)
        if not row or row["state"] == "left":
            return 200, {"ok": True, "room": room.id, "removed": False}
        row["state"] = "left"
        row["left"] = now
        room.members_rev += 1
        for node in [n for n, p in room.peers.items() if p.get("device") == device]:
            del room.peers[node]
        return 200, {"ok": True, "room": room.id, "removed": True, "members_rev": room.members_rev}

    def admit(self, key, device, body, headers, raw, path, now):
        room = self.room(key)
        caller = self.signer("POST", path, headers, raw, now)
        admitter = room.members.get(caller)
        if not admitter or admitter["state"] != "member" or admitter["proof"] is None:
            raise Refuse(403, "not_a_member")
        knock = room.members.get(device.lower())
        if not knock or knock["state"] != "knocking":
            raise Refuse(409, "not_knocking")
        admission = str((body or {}).get("admission", ""))
        if knock.get("kem"):
            admitted = verify_composite(caller, admission, admit_input_v2(room.id, device.lower(), knock["kem"], knock["sig_pk"]))
        else:
            admitted = verify(caller, admission, admit_input(room.id, device.lower(), knock["dh"]))
        if not admitted:
            raise Refuse(401, "bad_admission")
        knock["state"], knock["admitted_by"], knock["admission"] = "member", caller, admission
        room.members_rev += 1
        return 200, {"ok": True, "room": room.id, "device": device.lower(), "state": "member", "members_rev": room.members_rev}

    def post_key(self, key, body, headers, raw, path, now):
        room = self.room(key)
        caller = self.signer("POST", path, headers, raw, now)
        sender = self.member_of(room, caller)
        key_id, epoch, members = str(body.get("key_id", "")), body.get("epoch"), body.get("members")
        sig = str(body.get("sig", ""))
        if not key_id or not isinstance(epoch, int) or not isinstance(members, list):
            raise Refuse(400, "invalid_body")
        if sender.get("kem"):
            signed = verify_composite(caller, sig, key_input_v2(room.id, key_id, epoch, members))
        else:
            sig = sig.lower()
            signed = verify(caller, sig, key_input(room.id, key_id, epoch, members))
        if not signed:
            raise Refuse(401, "bad_key_signature")
        if len(members) > self.limits["members"]:
            raise Refuse(409, "room_full", limit=self.limits["members"])
        # one sealed copy for each of the members, as the service wants it
        if sorted(str(e.get("recipient", "")) for e in body.get("envelopes", [])) != sorted(str(m) for m in members):
            raise Refuse(400, "invalid_key")
        for envelope in body.get("envelopes", []):
            if len(str(envelope.get("sealed", ""))) > MAX_SEALED_CHARS:
                raise Refuse(400, "invalid_sealed", limit=MAX_SEALED_CHARS)
        if any(m not in room.members for m in members):
            raise Refuse(400, "unknown_recipient")
        if any(k["key_id"] == key_id for k in room.keys):
            return 200, {"ok": True, "room": room.id, "key_id": key_id, "epoch": epoch}
        for envelope in body.get("envelopes", []):
            self.seq += 1
            room.envelopes.append((self.seq, key_id, envelope["recipient"], envelope["sealed"]))
        room.keys.append({"key_id": key_id, "epoch": epoch, "sender": caller, "members": sorted(members), "sig": sig, "created": now})
        return 201, {"ok": True, "room": room.id, "key_id": key_id, "epoch": epoch}

    def keys_for(self, room, device, after):
        keys = []
        for seq, key_id, recipient, sealed in room.envelopes:
            if recipient != device or seq <= after:
                continue
            record = next((k for k in room.keys if k["key_id"] == key_id), None)
            if record:
                keys.append({"seq": seq, "key_id": key_id, "epoch": record["epoch"], "sender": record["sender"],
                             "members": record["members"], "sig": record["sig"], "sealed": sealed, "created": iso(record["created"])})
        return keys

    def list_keys(self, key, query):
        room = self.room(key)
        device = (query.get("for", [""])[0]).lower()
        after = int(query.get("after", ["0"])[0] or 0)
        keys = self.keys_for(room, device, after)
        return 200, {"room": room.id, "epoch": max([k["epoch"] for k in room.keys] or [0]), "keys": keys,
                     "next": keys[-1]["seq"] if keys else after}

    def moved_to_peers(self):
        if self.chat_over_peers:
            raise Refuse(410, "messages_moved_to_peers")

    def post_message(self, key, body, headers, raw, path, now):
        self.moved_to_peers()
        room = self.room(key)
        caller = self.signer("POST", path, headers, raw, now)
        sender = self.member_of(room, caller)
        mid, key_id, text, sig = (str(body.get(k, "")) for k in ("id", "key_id", "body", "sig"))
        if not mid or not key_id or not text:
            raise Refuse(400, "invalid_body")
        if len(text) > 8192:
            raise Refuse(413, "message_too_large", limit=8192)
        if sender.get("kem"):
            signed = verify_composite(caller, sig, message_input_v2(room.id, mid, key_id, text))
        else:
            signed = verify(caller, sig, message_input(room.id, mid, key_id, text))
        if not signed:
            raise Refuse(401, "bad_message_signature")
        refused = self.refused_devices(body.get("refused"), caller)
        key = next((k for k in room.keys if k["key_id"] == key_id), None)
        if key is None:
            raise Refuse(409, "unknown_key")
        # A repeated post first: what is in the log stays there, whoever has joined since.
        existing = next((m for m in room.messages if m["id"] == mid), None)
        if existing and existing["sender"] != caller:
            raise Refuse(409, "id_taken")
        if existing:
            return 200, {"ok": True, "room": room.id, "id": mid, "seq": existing["seq"], "key_id": existing["key_id"], "duplicate": True}
        # Every member is either in the key or refused by the sender's app, never both, and nobody else is in either.
        members = {device for device, row in room.members.items() if row["state"] == "member"}
        has_key = set(key["members"])
        if has_key & refused or has_key | refused != members:
            raise Refuse(409, "members_changed")
        self.seq += 1
        room.messages.append({"seq": self.seq, "id": mid, "sender": caller, "key_id": key_id, "body": text, "sig": sig, "created": now})
        return 201, {"ok": True, "room": room.id, "id": mid, "seq": self.seq, "key_id": key_id}

    def refused_devices(self, value, sender):
        """The devices of `refused` (`[{device, reason}]`): listed ones the sender's app does not accept, because their record does not pass
        its check. The service checks only the Ed25519 part of a signature."""
        if value is None:
            return set()
        if not isinstance(value, list) or len(value) > self.limits["members"]:
            raise Refuse(400, "invalid_message")
        devices = set()
        for entry in value:
            device = entry.get("device") if isinstance(entry, dict) else None
            if not isinstance(device, str) or not HEX64_RE.match(device) or entry.get("reason") not in REFUSAL_REASONS:
                raise Refuse(400, "invalid_message")
            if device in devices or device == sender:
                raise Refuse(400, "invalid_message")
            devices.add(device)
        return devices

    def messages_after(self, room, after, limit):
        found = [m for m in room.messages if m["seq"] > after][: limit + 1]
        more = len(found) > limit
        found = found[:limit]
        shown = [{"seq": m["seq"], "id": m["id"], "sender": m["sender"], "key_id": m["key_id"], "body": m["body"],
                  "sig": m["sig"], "created": iso(m["created"])} for m in found]
        return shown, (shown[-1]["seq"] if shown else after), more

    def list_messages(self, key, query):
        self.moved_to_peers()
        room = self.room(key)
        after = int(query.get("after", ["0"])[0] or 0)
        limit = min(int(query.get("limit", ["200"])[0] or 200), 200)
        shown, nxt, more = self.messages_after(room, after, limit)
        return 200, {"room": room.id, "messages": shown, "next": nxt, "more": more}

    def sync(self, key, query, origin, now):
        room = self.room(key)
        device = (query.get("for", [""])[0]).lower()
        after = int(query.get("after", ["0"])[0] or 0)
        keys_after = int(query.get("keys_after", ["0"])[0] or 0)
        known = query.get("members_rev", [None])[0]
        out = {"room": room.json(origin, self.chat_over_peers), "now": now, "members_rev": room.members_rev,
               "limits": dict(self.limits), "message_rule": "key_for_members"}
        if known is None or int(known) != room.members_rev:
            out["members"], out["left"] = self.members_of(room)
        keys = self.keys_for(room, device, keys_after)
        out["keys"] = keys
        out["keys_next"] = keys[-1]["seq"] if keys else keys_after
        out["epoch"] = max([k["epoch"] for k in room.keys] or [0])
        if self.chat_over_peers:
            room.messages = []
            out["messages"], out["next"], out["more"] = [], after, False
        else:
            shown, nxt, more = self.messages_after(room, after, 200)
            out["messages"], out["next"], out["more"] = shown, nxt, more
        return 200, out

    # ---- one request for all rooms ----

    def watch_read(self, headers, raw, path, now):
        """The request of `POST /sync`, checked."""
        try:
            body = json.loads(raw)
        except ValueError:
            raise Refuse(400, "invalid_body")
        if not isinstance(body, dict) or not isinstance(body.get("rooms"), list):
            raise Refuse(400, "invalid_sync")
        if not 1 <= len(body["rooms"]) <= MAX_WATCHED_ROOMS:
            raise Refuse(400, "too_many_rooms", limit=MAX_WATCHED_ROOMS)

        def count(value):
            if value is None:
                return 0
            if isinstance(value, bool) or not isinstance(value, int) or value < 0:
                raise Refuse(400, "invalid_sync")
            return value

        device = body.get("device")
        if device is not None:
            device = str(device).lower()
            if not HEX64_RE.match(device):
                raise Refuse(400, "invalid_device")
        node = body.get("node")
        if node is not None:
            node = {"id": str(node.get("node_id", "")).strip().lower(), "ticket": str(node.get("ticket", "")).strip()}
            if not NODE_ID_RE.match(node["id"]):
                raise Refuse(400, "invalid_node_id")
            if len(node["ticket"]) > 2048 or not TICKET_RE.match(node["ticket"]):
                raise Refuse(400, "invalid_ticket")
            if body.get("host") != headers.get("host"):
                raise Refuse(400, "wrong_host")
            if self.signer("POST", path, headers, raw, now) != device:
                raise Refuse(403, "not_your_record")
        items = []
        for r in body["rooms"]:
            room = str(r.get("room", "") if isinstance(r, dict) else "").lower()
            if not ROOM_ID_RE.match(room) or any(i["room"] == room for i in items):
                raise Refuse(400, "invalid_sync")
            rev = r.get("members_rev")
            items.append({"room": room, "after": count(r.get("after")), "keys_after": count(r.get("keys_after")),
                          "members_rev": None if rev is None else count(rev), "stored": count(r.get("stored")),
                          "peers": str(r.get("peers") or ""), "announce": r.get("announce") if node else None,
                          "chat_only": r.get("chat_only") is not False, "name": self.alias_of(r.get("alias"))})
        return {"device": device, "node": node, "host": headers.get("host"), "rooms": items, "wait": min(count(body.get("wait")), MAX_WAIT_SECONDS),
                "stay": min(count(body.get("stay")), MAX_STAY_SECONDS)}

    def watch_announce(self, ask, now):
        """Lists the app's endpoint in the rooms that ask for it, and takes note of what the device has stored."""
        refused = {}
        node, device = ask["node"], ask["device"]
        if node is None:
            return refused
        expires = now + max(self.peer_ttl_ms, (ask["wait"] + 60) * 1000, ask["stay"] * 1000)
        for item in ask["rooms"]:
            room = self.rooms.get(item["room"])
            if room is None:
                continue
            announce = item["announce"]
            if announce is True or isinstance(announce, str):
                own = self.live_peers(room, now).get(node["id"])
                if own and own["device"] == device and own["ticket"] == node["ticket"] and own["chat_only"] == item["chat_only"] \
                        and own["name"] == item["name"]:
                    own["updated"], own["expires"] = now, max(own["expires"], expires)
                else:
                    try:
                        if announce is True:
                            raise Refuse(409, "not_announced")
                        if not room.invite_key:
                            raise Refuse(409, "not_encrypted")
                        sig = self.announcement_sig(ask["host"], room, device, node["id"], node["ticket"], announce)
                        self.seat(room, node["id"], node["ticket"], item["name"], device, sig, item["chat_only"], now, expires)
                    except Refuse as refusal:
                        refused[room.id] = refusal.body["error"]
            row = room.members.get(device)
            if item["stored"] > 0 and row and row["state"] == "member":
                row["stored"] = max(row.get("stored", 0), item["stored"])
                least = min(r.get("stored", 0) for r in room.members.values() if r["state"] == "member")
                room.messages = [m for m in room.messages if m["seq"] > least]
        return refused

    def watch_news(self, ask, origin, now):
        """The rooms of the request that have something the app does not know yet, and whether there are more of them."""
        out = []
        for item in ask["rooms"]:
            room = self.rooms.get(item["room"])
            if room is None:
                out.append({"room": item["room"], "status": 404})
                continue
            own = ask["node"]["id"] if ask["node"] else None
            reader = room.members.get(ask["device"]) if ask["node"] else None
            whole = reader is not None and reader["state"] == "member"
            peers = [dict(self.peer_json(p), recent=now - p["updated"] < RECENT_MS)
                     for n, p in sorted(self.live_peers(room, now).items()) if n != own and (whole or now - p["updated"] < RECENT_MS)]
            shown = "\n".join("%s %s %s %s %s" % (p["node_id"], p["ticket"], p["chat_only"], p["name"], p["recent"]) for p in peers)
            tag = hashlib.sha256(shown.encode("utf-8")).hexdigest()[:16] if peers else ""
            unread = ask["device"] is not None and (
                item["members_rev"] != room.members_rev or bool(self.keys_for(room, ask["device"], item["keys_after"]))
                or (not self.chat_over_peers and any(m["seq"] > item["after"] for m in room.messages)))
            if not unread and tag == item["peers"]:
                continue
            if len(out) >= MAX_NEWS:
                return out, True
            entry = {"room": room.id, "status": 200, "peers": peers, "peers_tag": tag}
            if unread:
                query = {"for": [ask["device"]], "after": [str(item["after"])], "keys_after": [str(item["keys_after"])]}
                if item["members_rev"] is not None:
                    query["members_rev"] = [str(item["members_rev"])]
                entry["sync"] = self.sync(room.id, query, origin, now)[1]
            out.append(entry)
        return out, False

    def watch_rooms(self, headers, raw, path, origin):
        """Answers `POST /sync`: yields None each time it looked and there was nothing, at last the answer."""
        started = self.now()
        with self.lock:
            self.counts["POST /sync"] = self.counts.get("POST /sync", 0) + 1
            if not self.watch:
                raise Refuse(404, "not_found")
            ask = self.watch_read(headers, raw, path, started)
            refused = self.watch_announce(ask, started)
        while True:
            now = self.now()
            with self.lock:
                rooms, more = self.watch_news(ask, origin, now)
            if rooms or refused or now >= started + ask["wait"] * 1000:
                yield {"now": now, "rooms": rooms, "more": more, "refused": refused}
                return
            yield None

    # ---- dispatch ----

    def handle(self, method, raw_path, headers, raw, origin):
        parsed = urllib.parse.urlsplit(raw_path)
        path = parsed.path
        query = urllib.parse.parse_qs(parsed.query)
        parts = [p for p in path.split("/") if p]
        now = self.now()
        body = None
        if raw:
            try:
                body = json.loads(raw)
            except ValueError:
                raise Refuse(400, "invalid_body")
        route = "other"
        with self.lock:
            if parts == ["health"]:
                route = "GET /health"
                result = (200, {"ok": True, "service": "meet"})
            elif parts == ["__standin", "stats"]:
                route = "GET /__standin/stats"
                result = (200, {"verifies_signatures": Ed25519PublicKey is not None, "requests": dict(self.counts),
                                "rooms": len(self.rooms)})
            elif parts == ["rooms"] and method == "POST":
                route = "POST /rooms"
                result = self.create_room(body, origin, now)
            elif len(parts) == 2 and parts[0] == "rooms" and method in ("GET", "HEAD"):
                route = "GET /rooms/<room>"
                result = (200, self.room(parts[1]).json(origin, self.chat_over_peers))
            elif len(parts) >= 3 and parts[0] == "rooms":
                sub = parts[2]
                key = parts[1]
                if sub == "peers" and len(parts) == 3 and method == "POST":
                    route = "POST /rooms/<room>/peers"
                    result = self.announce(key, body, headers, raw, path, now)
                elif sub == "peers" and len(parts) == 3 and method == "GET":
                    route = "GET /rooms/<room>/peers"
                    result = self.list_peers(key, query, now)
                elif sub == "peers" and len(parts) == 4 and method == "DELETE":
                    route = "DELETE /rooms/<room>/peers/<node>"
                    result = self.leave_peer(key, parts[3], headers, raw, path, now)
                elif sub == "members" and len(parts) == 3 and method == "GET":
                    route = "GET /rooms/<room>/members"
                    result = self.list_members(key)
                elif sub == "members" and len(parts) == 4 and method == "PUT":
                    route = "PUT /rooms/<room>/members/<device>"
                    result = self.put_member(key, parts[3], body, headers, raw, path, now)
                elif sub == "members" and len(parts) == 4 and method == "DELETE":
                    route = "DELETE /rooms/<room>/members/<device>"
                    result = self.delete_member(key, parts[3], headers, raw, path, now)
                elif sub == "members" and len(parts) == 5 and parts[4] == "admit" and method == "POST":
                    route = "POST /rooms/<room>/members/<device>/admit"
                    result = self.admit(key, parts[3], body, headers, raw, path, now)
                elif sub == "keys" and len(parts) == 3 and method == "POST":
                    route = "POST /rooms/<room>/keys"
                    result = self.post_key(key, body or {}, headers, raw, path, now)
                elif sub == "keys" and len(parts) == 3 and method == "GET":
                    route = "GET /rooms/<room>/keys"
                    result = self.list_keys(key, query)
                elif sub == "messages" and len(parts) == 3 and method == "POST":
                    route = "POST /rooms/<room>/messages"
                    result = self.post_message(key, body or {}, headers, raw, path, now)
                elif sub == "messages" and len(parts) == 3 and method == "GET":
                    route = "GET /rooms/<room>/messages"
                    result = self.list_messages(key, query)
                elif sub == "sync" and len(parts) == 3 and method == "GET":
                    route = "GET /rooms/<room>/sync"
                    result = self.sync(key, query, origin, now)
                else:
                    raise Refuse(404, "not_found")
            else:
                raise Refuse(404, "not_found")
            self.counts[route] = self.counts.get(route, 0) + 1
        return route, result

    def body_limit(self, method, raw_path):
        """The bytes the body of this request may have: the key upload, a message, or any other."""
        parts = [p for p in urllib.parse.urlsplit(raw_path).path.split("/") if p]
        if parts == ["sync"]:
            return MAX_SYNC_BODY_BYTES
        if len(parts) == 3 and parts[0] == "rooms" and method == "POST":
            if parts[2] == "keys":
                return self.limits["key_body_bytes"]
            if parts[2] == "messages":
                return self.limits["message_body_bytes"]
        return self.limits["body_bytes"]

    def write_log(self, entry):
        if self.log:
            with self.lock:
                self.log.write(json.dumps(entry) + "\n")
                self.log.flush()


def make_handler(service):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def reply(self, status, body):
            data = json.dumps(body).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(data)

        def reply_held(self, answers):
            """The answer of a held request: spaces while there is nothing to say, then the JSON."""
            def chunk(data):
                self.wfile.write(b"%x\r\n%s\r\n" % (len(data), data))
                self.wfile.flush()

            body = next(answers)
            if body is not None:
                self.reply(200, body)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            beat = time.time()
            try:
                while body is None:
                    time.sleep(CHECK_SECONDS)
                    body = next(answers)
                    if body is None and time.time() - beat >= HEARTBEAT_SECONDS:
                        beat = time.time()
                        chunk(b" ")
                chunk(json.dumps(body).encode("utf-8"))
                self.wfile.write(b"0\r\n\r\n")
            except OSError:  # the app hung up
                self.close_connection = True

        def serve(self):
            length = int(self.headers.get("Content-Length") or 0)
            limit = service.body_limit(self.command, self.path)
            if length > limit:
                # the body is not read: the connection is closed after the answer
                self.close_connection = True
                self.reply(413, {"error": "body_too_large", "message": "bodies are limited to %d bytes" % limit, "limit": limit})
                return
            raw = self.rfile.read(length) if length else b""
            headers = {k.lower(): v for k, v in self.headers.items()}
            origin = "http://%s" % (self.headers.get("Host") or "127.0.0.1")
            started = time.time()
            path = self.path.split("?")[0]
            try:
                if self.command == "POST" and path == "/sync":
                    status = 200
                    self.reply_held(service.watch_rooms(headers, raw, path, origin))
                else:
                    _route, (status, body) = service.handle(self.command, self.path, headers, raw, origin)
                    self.reply(status, body)
            except Refuse as refusal:
                status = refusal.status
                self.reply(status, refusal.body)
            service.write_log({"t": round(started, 3), "method": self.command, "path": self.path.split("?")[0],
                               "status": status, "ms": round((time.time() - started) * 1000, 1)})

        do_GET = do_POST = do_PUT = do_DELETE = do_HEAD = serve

        def log_message(self, *args):
            pass

    return Handler


def start(port=0, peer_ttl_seconds=120, log_path=None, host="127.0.0.1", require_kem=False, watch=True):
    """Starts the service on `port` (0: the system picks); returns (server, url). `server.shutdown()` stops it."""
    log = open(log_path, "a", encoding="utf-8") if log_path else None
    service = Service(peer_ttl_seconds, log, require_kem, watch)
    server = http.server.ThreadingHTTPServer((host, port), make_handler(service))
    server.daemon_threads = True
    server.service = service
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, "http://%s:%d" % ("127.0.0.1" if host in ("0.0.0.0", "") else host, server.server_address[1])


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--host", default="127.0.0.1", help="the address to listen on (0.0.0.0: every network of this computer)")
    parser.add_argument("--port", type=int, default=8790)
    parser.add_argument("--peer-ttl", type=int, default=120, help="seconds a peer stays listed after its last announcement")
    parser.add_argument("--log", help="one JSON line per request")
    parser.add_argument("--require-kem", action="store_true", help="refuse a member record of version 1 (the Worker's REQUIRE_KEM)")
    parser.add_argument("--no-sync", action="store_true", help="answer POST /sync with 404, as a service from before that route")
    args = parser.parse_args()
    server, url = start(args.port, args.peer_ttl, args.log, args.host, args.require_kem, not args.no_sync)
    print("meetings service stand-in at %s (signatures %s)" % (url, "verified" if Ed25519PublicKey else "NOT verified: pip install cryptography"), flush=True)
    try:
        threading.Event().wait()
    except KeyboardInterrupt:
        server.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
