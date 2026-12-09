#!/usr/bin/env python3
"""Tests of the meetings service stand-in (scripts/meet_standin.py) the way AzMeet talks to it: signed requests,
an encrypted room, announcements that expire. The signatures need the `cryptography` package; without it
those tests are skipped (the stand-in then verifies nothing and says so).

    python3 -I scripts/test_meet_standin.py
"""

import hashlib
import json
import os
import sys
import time
import unittest
import urllib.error
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import meet_standin as standin  # noqa: E402

try:
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
except ImportError:
    Ed25519PrivateKey = None


class Key:
    def __init__(self):
        self.private = Ed25519PrivateKey.generate()
        self.id = self.private.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw).hex()

    def sign(self, text):
        return self.private.sign(text.encode("utf-8")).hex()


def lines(*parts):
    return "\n".join(str(p) for p in parts)


class Client:
    def __init__(self, url):
        self.url = url

    def call(self, method, path, body=None, device=None, tamper=False):
        data = json.dumps(body).encode("utf-8") if body is not None else b""
        request = urllib.request.Request(self.url + path, data=data or None, method=method)
        if device is not None:
            ts = int(time.time() * 1000)
            request.add_header("x-azmeet-device", device.id)
            request.add_header("x-azmeet-ts", str(ts))
            signed = standin.request_input(method, path.split("?")[0], ts, data)
            request.add_header("x-azmeet-sig", device.sign(signed + ("x" if tamper else "")))
        try:
            with urllib.request.urlopen(request, timeout=5) as response:
                return response.status, json.loads(response.read() or b"{}")
        except urllib.error.HTTPError as e:
            return e.code, json.loads(e.read() or b"{}")


@unittest.skipIf(Ed25519PrivateKey is None, "the cryptography package is not installed")
class StandIn(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server, cls.url = standin.start(0, peer_ttl_seconds=1)
        cls.client = Client(cls.url)

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()

    def room_with_member(self):
        invite, device = Key(), Key()
        status, room = self.client.call("POST", "/rooms", {"invite_key": invite.id})
        self.assertEqual(status, 201)
        room_id, dh, sealed, ts = room["room"], "ab" * 32, "c2VhbGVk", int(time.time() * 1000)
        record = {
            "dh": dh, "sealed_name": sealed, "ts": ts,
            "sig": device.sign(standin.member_input(room_id, device.id, dh, sealed, None, ts)),
            "proof": invite.sign(standin.proof_input(room_id, device.id, dh)),
        }
        status, answer = self.client.call("PUT", "/rooms/%s/members/%s" % (room_id, device.id), record, device)
        self.assertEqual((status, answer["state"]), (200, "member"))
        return room_id, device

    def announce(self, room_id, device, node, tamper_record=False):
        ticket = "endpoint" + "f" * 40
        body = {"node_id": node, "ticket": ticket, "device": device.id,
                "sig": device.sign(standin.peer_input(room_id, node, ticket + ("x" if tamper_record else "")))}
        return self.client.call("POST", "/rooms/%s/peers" % room_id, body, device)

    def test_a_room_has_a_code_and_is_found_by_it(self):
        status, room = self.client.call("POST", "/rooms", {})
        self.assertEqual(status, 201)
        self.assertRegex(room["code"], r"^[2-9a-hjkmnp-z]{3}-[2-9a-hjkmnp-z]{3}-[2-9a-hjkmnp-z]{3}$")
        self.assertEqual(self.client.call("GET", "/rooms/" + room["code"])[1]["room"], room["room"])
        self.assertEqual(self.client.call("GET", "/rooms/" + "0" * 26)[0], 404)

    def test_an_announcement_is_listed_with_its_signature_and_expires(self):
        room_id, device = self.room_with_member()
        node = "1" * 64
        self.assertEqual(self.announce(room_id, device, node)[0], 200)
        peers = self.client.call("GET", "/rooms/%s/peers" % room_id)[1]["peers"]
        self.assertEqual([p["node_id"] for p in peers], [node])
        self.assertEqual(peers[0]["device"], device.id)
        self.assertEqual(self.client.call("GET", "/rooms/%s/peers?except=%s" % (room_id, node))[1]["peers"], [])
        time.sleep(1.2)
        self.assertEqual(self.client.call("GET", "/rooms/%s/peers" % room_id)[1]["peers"], [], "the ticket's time is up")

    def test_a_wrong_signature_or_none_is_refused(self):
        room_id, device = self.room_with_member()
        node = "2" * 64
        self.assertEqual(self.announce(room_id, device, node, tamper_record=True)[0], 401)
        status, _ = self.client.call("POST", "/rooms/%s/peers" % room_id, {"node_id": node, "ticket": "endpointabc", "device": device.id})
        self.assertEqual(status, 401)
        ticket = "endpoint" + "f" * 40
        body = {"node_id": node, "ticket": ticket, "device": device.id, "sig": device.sign(standin.peer_input(room_id, node, ticket))}
        self.assertEqual(self.client.call("POST", "/rooms/%s/peers" % room_id, body, device, tamper=True)[0], 401)

    def test_another_device_cannot_announce_for_a_member_or_take_its_endpoint_off(self):
        room_id, device = self.room_with_member()
        stranger = Key()
        node = "3" * 64
        self.assertEqual(self.announce(room_id, device, node)[0], 200)
        self.assertEqual(self.client.call("DELETE", "/rooms/%s/peers/%s" % (room_id, node), None, stranger)[0], 403)
        self.assertEqual(self.client.call("DELETE", "/rooms/%s/peers/%s" % (room_id, node), None, device)[1]["removed"], True)
        self.assertEqual(self.client.call("DELETE", "/rooms/%s/peers/%s" % (room_id, node), None, device)[1]["removed"], False)

    def test_a_key_and_a_message_are_kept_and_read_back_for_the_recipient(self):
        room_id, device = self.room_with_member()
        key_id, members = "a" * 32, [device.id]
        key = {"key_id": key_id, "epoch": 1, "members": members, "sig": device.sign(standin.key_input(room_id, key_id, 1, members)),
               "envelopes": [{"recipient": device.id, "sealed": "c2VhbGVk"}]}
        self.assertEqual(self.client.call("POST", "/rooms/%s/keys" % room_id, key, device)[0], 201)
        self.assertEqual(self.client.call("POST", "/rooms/%s/keys" % room_id, key, device)[0], 200)
        body = "aGVsbG8="
        message = {"id": "b" * 32, "key_id": key_id, "body": body,
                   "sig": device.sign(standin.message_input(room_id, "b" * 32, key_id, body))}
        self.assertEqual(self.client.call("POST", "/rooms/%s/messages" % room_id, message, device)[0], 201)
        status, answer = self.client.call("GET", "/rooms/%s/sync?for=%s" % (room_id, device.id))
        self.assertEqual(status, 200)
        self.assertEqual([k["key_id"] for k in answer["keys"]], [key_id])
        self.assertEqual([m["body"] for m in answer["messages"]], [body])


@unittest.skipIf(Ed25519PrivateKey is None, "the cryptography package is not installed")
class ChatOverPeers(unittest.TestCase):
    def test_a_message_is_refused_and_the_room_says_the_chat_is_over_the_peers(self):
        server, url = standin.start(0)
        server.service.chat_over_peers = True
        client = Client(url)
        try:
            invite, device = Key(), Key()
            room = client.call("POST", "/rooms", {"invite_key": invite.id})[1]
            self.assertEqual(room["chat"], "peers")
            status, _ = client.call("POST", "/rooms/%s/messages" % room["room"], {"id": "b" * 32, "key_id": "a" * 32, "body": "aGk=", "sig": "0" * 128}, device)
            self.assertEqual(status, 410)
            self.assertEqual(client.call("GET", "/rooms/%s/messages" % room["room"])[0], 410)
            answer = client.call("GET", "/rooms/%s/sync?for=%s" % (room["room"], device.id))[1]
            self.assertEqual((answer["messages"], answer["more"], answer["room"]["chat"]), ([], False, "peers"))
        finally:
            server.shutdown()


class Plain(unittest.TestCase):
    def test_the_shape_of_a_request_signature_input(self):
        self.assertEqual(standin.request_input("GET", "/rooms/x", 5, b""),
                         "azmeet/v1/request\nGET\n/rooms/x\n5\n" + hashlib.sha256(b"").hexdigest())

    def test_without_the_package_the_stand_in_says_it_verifies_nothing(self):
        server, url = standin.start(0)
        try:
            stats = json.loads(urllib.request.urlopen(url + "/__standin/stats").read())
            self.assertEqual(stats["verifies_signatures"], standin.Ed25519PublicKey is not None)
        finally:
            server.shutdown()


if __name__ == "__main__":
    unittest.main()
