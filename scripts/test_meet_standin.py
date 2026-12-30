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
import threading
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
        # the host a request is signed for, when it is another one than this service
        self.signed_for = None

    def call(self, method, path, body=None, device=None, tamper=False):
        data = json.dumps(body).encode("utf-8") if body is not None else b""
        request = urllib.request.Request(self.url + path, data=data or None, method=method)
        if device is not None:
            ts = int(time.time() * 1000)
            request.add_header("x-azmeet-device", device.id)
            request.add_header("x-azmeet-ts", str(ts))
            signed = standin.request_input(self.signed_for or self.url.split("//")[1], method, path.split("?")[0], ts, data)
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

    def host(self):
        return self.url.split("//")[1]

    def announce(self, room_id, device, node, tamper_record=False, server=None):
        ticket = "endpoint" + "f" * 40
        body = {"node_id": node, "ticket": ticket, "device": device.id,
                "sig": device.sign(standin.peer_input(server or self.host(), room_id, node, ticket + ("x" if tamper_record else "")))}
        return self.client.call("POST", "/rooms/%s/peers" % room_id, body, device)

    def test_what_was_signed_for_another_service_is_refused_for_each_kind_of_request(self):
        ada, cleo, invite, node, ts = Key(), Key(), Key(), "7" * 64, int(time.time() * 1000)
        room = self.client.call("POST", "/rooms", {"invite_key": invite.id})[1]["room"]
        base, dh, sealed, ticket = "/rooms/" + room, "ab" * 32, "c2VhbGVk", "endpoint" + "f" * 40
        knock = {"dh": dh, "sealed_name": None, "name": "Cleo", "ts": ts, "proof": None,
                 "sig": cleo.sign(standin.member_input(room, cleo.id, dh, None, "Cleo", ts))}
        self.assertEqual(self.client.call("PUT", "%s/members/%s" % (base, cleo.id), knock, cleo)[1]["state"], "knocking")
        both, key_id = sorted([ada.id, cleo.id]), "a" * 32
        peer_sig = ada.sign(standin.peer_input(self.host(), room, node, ticket))
        kinds = [
            ("join", "PUT", "%s/members/%s" % (base, ada.id),
             {"dh": dh, "sealed_name": sealed, "ts": ts, "sig": ada.sign(standin.member_input(room, ada.id, dh, sealed, None, ts)),
              "proof": invite.sign(standin.proof_input(room, ada.id, dh))}, 200),
            ("let in", "POST", "%s/members/%s/admit" % (base, cleo.id), {"admission": ada.sign(standin.admit_input(room, cleo.id, dh))}, 200),
            ("room key", "POST", base + "/keys",
             {"key_id": key_id, "epoch": 1, "members": both, "sig": ada.sign(standin.key_input(room, key_id, 1, both)),
              "envelopes": [{"recipient": d, "sealed": sealed} for d in both]}, 201),
            ("message", "POST", base + "/messages",
             {"id": "b" * 32, "key_id": key_id, "body": "aGk=", "sig": ada.sign(standin.message_input(room, "b" * 32, key_id, "aGk="))}, 201),
            ("announce", "POST", base + "/peers", {"node_id": node, "ticket": ticket, "device": ada.id, "sig": peer_sig}, 200),
            ("take off", "DELETE", "%s/peers/%s" % (base, node), None, 200),
            ("ask for all rooms", "POST", "/sync",
             {"device": ada.id, "wait": 0, "host": self.host(), "node": {"node_id": node, "ticket": ticket}, "rooms": [{"room": room, "announce": peer_sig}]}, 200),
            ("leave", "DELETE", "%s/members/%s" % (base, ada.id), None, 200),
        ]
        elsewhere = Client(self.url)
        elsewhere.signed_for = "meet.evil.example"
        for kind, method, path, body, accepted in kinds:
            with self.subTest(kind):
                status, answer = elsewhere.call(method, path, body, ada)
                self.assertEqual((status, answer.get("error")), (401, "bad_signature"))
                self.assertEqual(self.client.call(method, path, body, ada)[0], accepted, "the same request, signed for this service")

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
        self.assertEqual(self.announce(room_id, device, node, server="meet.evil.example")[0], 401, "signed for another service")
        status, _ = self.client.call("POST", "/rooms/%s/peers" % room_id, {"node_id": node, "ticket": "endpointabc", "device": device.id})
        self.assertEqual(status, 401)
        ticket = "endpoint" + "f" * 40
        body = {"node_id": node, "ticket": ticket, "device": device.id, "sig": device.sign(standin.peer_input(self.host(), room_id, node, ticket))}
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
class AllRoomsInOneRequest(unittest.TestCase):
    """`POST /sync`, as the Worker answers it (cf-workers/meet/src/watch.js)."""

    @classmethod
    def setUpClass(cls):
        cls.server, cls.url = standin.start(0)
        cls.client = Client(cls.url)

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()

    def room_of(self, *devices):
        invite = Key()
        room = self.client.call("POST", "/rooms", {"invite_key": invite.id})[1]["room"]
        for device in devices:
            dh, ts = "ab" * 32, int(time.time() * 1000)
            record = {"dh": dh, "sealed_name": "c2VhbGVk", "ts": ts,
                      "sig": device.sign(standin.member_input(room, device.id, dh, "c2VhbGVk", None, ts)),
                      "proof": invite.sign(standin.proof_input(room, device.id, dh))}
            self.assertEqual(self.client.call("PUT", "/rooms/%s/members/%s" % (room, device.id), record, device)[0], 200)
        members = sorted(d.id for d in devices)
        key = {"key_id": "a" * 32, "epoch": 1, "members": members, "envelopes": [{"recipient": m, "sealed": "c2VhbGVk"} for m in members],
               "sig": devices[0].sign(standin.key_input(room, "a" * 32, 1, members))}
        self.assertEqual(self.client.call("POST", "/rooms/%s/keys" % room, key, devices[0])[0], 201)
        return room

    def post(self, room, device, mid):
        message = {"id": mid * 32, "key_id": "a" * 32, "body": "aGk=",
                   "sig": device.sign(standin.message_input(room, mid * 32, "a" * 32, "aGk="))}
        status, answer = self.client.call("POST", "/rooms/%s/messages" % room, message, device)
        self.assertEqual(status, 201)
        return answer["seq"]

    def ask(self, device, rooms, wait=0, node=None, stay=0):
        body = {"device": device.id, "wait": wait, "front": True, "stay": stay, "rooms": rooms}
        if node is not None:
            body["node"] = {"node_id": node, "ticket": "endpoint" + node}
            body["host"] = self.url.split("//")[1]
        return self.client.call("POST", "/sync", body, device if node else None)

    def announcement(self, room, device, node):
        return device.sign(standin.peer_input(self.url.split("//")[1], room, node, "endpoint" + node))

    def caught_up(self, device, room):
        """The entry of a device that has read everything there is."""
        entry = self.ask(device, [{"room": room}])[1]["rooms"][0]
        return {"room": room, "after": entry["sync"]["next"], "keys_after": entry["sync"]["keys_next"],
                "members_rev": entry["sync"]["members_rev"], "peers": entry["peers_tag"]}

    def test_only_a_room_with_news_is_in_the_answer(self):
        ada, ben = Key(), Key()
        one, two = self.room_of(ada, ben), self.room_of(ada, ben)
        read = [self.caught_up(ben, one), self.caught_up(ben, two)]
        self.assertEqual(self.ask(ben, read)[1]["rooms"], [])
        self.post(two, ada, "1")
        rooms = self.ask(ben, read)[1]["rooms"]
        self.assertEqual([(r["room"], len(r["sync"]["messages"])) for r in rooms], [(two, 1)])
        gone = self.ask(ben, [{"room": "0" * 26}])[1]["rooms"]
        self.assertEqual(gone, [{"room": "0" * 26, "status": 404}])

    def test_a_held_request_is_answered_when_a_message_comes(self):
        ada, ben = Key(), Key()
        room = self.room_of(ada, ben)
        read = self.caught_up(ben, room)
        started = time.time()
        later = threading.Timer(0.6, self.post, (room, ada, "2"))
        later.start()
        answer = self.ask(ben, [read], wait=4)[1]
        later.join()
        self.assertEqual(len(answer["rooms"][0]["sync"]["messages"]), 1)
        self.assertTrue(0.5 < time.time() - started < 3)
        self.assertEqual(self.ask(ben, [dict(read, after=answer["rooms"][0]["sync"]["next"])], wait=1)[1]["rooms"], [])

    def test_an_endpoint_is_announced_once_and_stays_as_long_as_it_says(self):
        ada, ben = Key(), Key()
        room, node = self.room_of(ada, ben), "4" * 64
        self.assertEqual(self.ask(ada, [{"room": room, "announce": True}], node=node)[1]["refused"], {room: "not_announced"})
        signed = {"room": room, "announce": self.announcement(room, ada, node)}
        self.assertEqual(self.ask(ada, [signed], node=node, stay=9000)[1]["refused"], {})
        self.assertEqual(self.ask(ada, [{"room": room, "announce": True}], node=node)[1]["refused"], {})
        peers = self.ask(ben, [{"room": room}])[1]["rooms"][0]["peers"]
        self.assertEqual([(p["node_id"], p["device"], p["recent"], p["chat_only"]) for p in peers], [(node, ada.id, True, True)])
        left = self.server.service.rooms[room].peers[node]["expires"] - time.time() * 1000
        self.assertGreater(left, 8_900_000)
        self.assertEqual(self.ask(ben, [{"room": room, "announce": self.announcement(room, ada, node)}], node=node)[1]["refused"],
                         {room: "bad_peer_signature"})

    def test_an_announcement_keeps_a_pseudonym_and_no_other_name(self):
        ada, ben = Key(), Key()
        room, node = self.room_of(ada, ben), "8" * 64
        for alias, kept in (("Ada", "Guest"), ("ab12" * 6, "ab12" * 6)):
            self.ask(ada, [{"room": room, "announce": self.announcement(room, ada, node), "alias": alias}], node=node)
            peers = self.client.call("GET", "/rooms/%s/peers" % room)[1]["peers"]
            self.assertEqual([p["name"] for p in peers], [kept])

    def test_a_message_goes_once_every_member_has_stored_it(self):
        ada, ben = Key(), Key()
        room = self.room_of(ada, ben)
        seq = self.post(room, ada, "3")
        kept = self.server.service.rooms[room]
        self.ask(ada, [{"room": room, "stored": seq}], node="5" * 64)
        self.ask(ben, [{"room": room, "stored": seq}])
        self.assertEqual(len(kept.messages), 1, "an unsigned request says nothing about what is stored")
        self.ask(ben, [{"room": room, "after": seq}], node="6" * 64)
        self.assertEqual(len(kept.messages), 1, "what was read is not stored yet")
        self.ask(ben, [{"room": room, "stored": seq}], node="6" * 64)
        self.assertEqual(kept.messages, [])

    def join(self, room, invite, device):
        dh, ts = "ab" * 32, int(time.time() * 1000)
        record = {"dh": dh, "sealed_name": "c2VhbGVk", "ts": ts,
                  "sig": device.sign(standin.member_input(room, device.id, dh, "c2VhbGVk", None, ts)),
                  "proof": invite.sign(standin.proof_input(room, device.id, dh))}
        self.assertEqual(self.client.call("PUT", "/rooms/%s/members/%s" % (room, device.id), record, device)[0], 200)

    def key(self, room, device, key_id, *members):
        listed = sorted(d.id for d in members)
        key = {"key_id": key_id, "epoch": 1, "members": listed, "envelopes": [{"recipient": m, "sealed": "c2VhbGVk"} for m in listed],
               "sig": device.sign(standin.key_input(room, key_id, 1, listed))}
        self.assertEqual(self.client.call("POST", "/rooms/%s/keys" % room, key, device)[0], 201)

    def send(self, room, device, mid, key_id, refused=None):
        message = {"id": mid * 32, "key_id": key_id, "body": "aGk=",
                   "sig": device.sign(standin.message_input(room, mid * 32, key_id, "aGk="))}
        if refused is not None:
            message["refused"] = [{"device": d, "reason": why} for d, why in refused]
        status, answer = self.client.call("POST", "/rooms/%s/messages" % room, message, device)
        return status, answer.get("error")

    def test_a_message_is_taken_only_under_a_key_for_the_members(self):
        ada, ben, cleo, invite = Key(), Key(), Key(), Key()
        room = self.client.call("POST", "/rooms", {"invite_key": invite.id})[1]["room"]
        self.join(room, invite, ada)
        self.join(room, invite, ben)
        both, three = "b" * 32, "c" * 32
        self.key(room, ada, both, ada, ben)
        self.assertEqual(self.send(room, ada, "1", both), (201, None))
        self.join(room, invite, cleo)
        self.assertEqual(self.send(room, ada, "2", both), (409, "members_changed"))
        self.assertEqual(self.send(room, ada, "1", both), (200, None), "what is in the log stays there")
        self.assertEqual(self.send(room, ada, "2", both, [(cleo.id, "bad_signature")]), (201, None))
        self.key(room, ada, three, ada, ben, cleo)
        self.assertEqual(self.send(room, ada, "3", three), (201, None))
        self.assertEqual(self.send(room, ada, "4", three, [(cleo.id, "bad_signature")]), (409, "members_changed"), "in both")
        self.assertEqual(self.send(room, ada, "4", three, [("9" * 64, "bad_signature")]), (409, "members_changed"), "no member")
        for bad in ([(ada.id, "bad_signature")], [(cleo.id, "because")], [(cleo.id, "unreadable")] * 2):
            self.assertEqual(self.send(room, ada, "4", both, bad), (400, "invalid_message"))
        self.assertEqual(self.client.call("DELETE", "/rooms/%s/members/%s" % (room, cleo.id), None, cleo)[0], 200)
        self.assertEqual(self.send(room, ada, "4", three), (409, "members_changed"), "she has left")
        self.assertEqual(self.send(room, ada, "4", both), (201, None))

    def test_a_device_speaks_only_for_itself(self):
        ada, ben = Key(), Key()
        room = self.room_of(ada, ben)
        body = {"device": ada.id, "rooms": [{"room": room, "stored": 1}], "node": {"node_id": "7" * 64, "ticket": "endpoint7"}}
        self.assertEqual(self.client.call("POST", "/sync", body, ada)[1]["error"], "wrong_host")
        body["host"] = self.url.split("//")[1]
        self.assertEqual(self.client.call("POST", "/sync", body, ben)[0], 403)
        self.assertEqual(self.client.call("POST", "/sync", body)[0], 401)

    def test_a_service_from_before_this_route_answers_404(self):
        server, url = standin.start(0, watch=False)
        try:
            self.assertEqual(Client(url).call("POST", "/sync", {"rooms": []})[0], 404)
        finally:
            server.shutdown()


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
        self.assertEqual(standin.request_input("s", "GET", "/rooms/x", 5, b""),
                         "azmeet/v2/request\ns\nGET\n/rooms/x\n5\n" + hashlib.sha256(b"").hexdigest())

    def test_without_the_package_the_stand_in_says_it_verifies_nothing(self):
        server, url = standin.start(0)
        try:
            stats = json.loads(urllib.request.urlopen(url + "/__standin/stats").read())
            self.assertEqual(stats["verifies_signatures"], standin.Ed25519PublicKey is not None)
        finally:
            server.shutdown()


if __name__ == "__main__":
    unittest.main()
