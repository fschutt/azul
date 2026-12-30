#!/usr/bin/env python3
"""Tests of the meetings service stand-in (scripts/meet_standin.py) for records of version 2
(apps/meet/CRYPTO.md, section 12): the KEM and signature key bundles in a member record, the
composite signature of which only the Ed25519 part is checked (as the Worker does), the numbers the room view
lists, the member cap and the body limits. The KEM bundle, the rest of the signature key bundle and the set are
random bytes of the right size: throw-away values that stand for nothing. The signatures need the `cryptography`
package; without it these tests are skipped.

    python3 -I scripts/test_meet_standin_v2.py
"""

import base64
import os
import sys
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import meet_standin as standin  # noqa: E402
from test_meet_standin import Client, Ed25519PrivateKey, Key  # noqa: E402


def b64(data):
    return base64.b64encode(data).decode("ascii")


def bundles(device):
    """A KEM bundle and a signature key bundle for `device`: its Ed25519 key, then random bytes."""
    return b64(os.urandom(1665)), b64(bytes.fromhex(device.id) + os.urandom(2592))


def composite(key, text):
    return "%s.%s" % (key.sign(text), b64(os.urandom(4750)))


@unittest.skipIf(Ed25519PrivateKey is None, "the cryptography package is not installed")
class VersionTwo(unittest.TestCase):
    def setUp(self):
        self.server, self.url = standin.start(0)
        self.service = self.server.service
        self.client = Client(self.url)

    def tearDown(self):
        self.server.shutdown()

    def room(self):
        invite = Key()
        status, room = self.client.call("POST", "/rooms", {"invite_key": invite.id})
        self.assertEqual(status, 201)
        return room["room"], invite

    def record(self, room_id, invite, device, kem, sig_pk, ts=None, with_proof=True):
        ts = ts or int(time.time() * 1000)
        record = {
            "kem": kem, "sig_pk": sig_pk, "sealed_name": "c2VhbGVk", "ts": ts, "wire": 6,
            "sig": composite(device, standin.member_input_v2(room_id, device.id, kem, sig_pk, "c2VhbGVk", None, ts)),
        }
        if with_proof:
            record["proof"] = invite.sign(standin.proof_input_v2(room_id, device.id, kem, sig_pk))
        return record

    def join(self, room_id, invite, device=None):
        device = device or Key()
        kem, sig_pk = bundles(device)
        record = self.record(room_id, invite, device, kem, sig_pk)
        status, answer = self.client.call("PUT", "/rooms/%s/members/%s" % (room_id, device.id), record, device)
        return status, answer, device, kem, sig_pk

    def test_a_member_of_version_2_is_kept_with_its_bundles_and_listed_with_them(self):
        room_id, invite = self.room()
        status, answer, device, kem, sig_pk = self.join(room_id, invite)
        self.assertEqual((status, answer["state"]), (200, "member"))
        members = self.client.call("GET", "/rooms/%s/members" % room_id)[1]["members"]
        self.assertEqual([m["device"] for m in members], [device.id])
        self.assertEqual((members[0]["kem"], members[0]["sig_pk"]), (kem, sig_pk))
        self.assertEqual(members[0]["dh"], "", "no X25519 key")
        self.assertRegex(members[0]["sig"], r"^[0-9a-f]{128}\.[A-Za-z0-9+/]+=*$")

    def test_only_the_ed25519_part_of_a_record_is_checked_and_it_is_checked(self):
        room_id, invite = self.room()
        device = Key()
        kem, sig_pk = bundles(device)
        ts = int(time.time() * 1000)
        path = "/rooms/%s/members/%s" % (room_id, device.id)
        good = self.record(room_id, invite, device, kem, sig_pk, ts)
        # The set after the dot is for the other devices: the service takes any set.
        other_set = dict(good, sig="%s.%s" % (good["sig"].split(".")[0], b64(os.urandom(4750))))
        self.assertEqual(self.client.call("PUT", path, other_set, device)[0], 200)
        # A signature of another text, or by another key, does not do.
        wrong_text = dict(good, ts=ts + 1)
        self.assertEqual(self.client.call("PUT", path, wrong_text, device)[1]["error"], "bad_record_signature")
        stranger = Key()
        by_stranger = dict(good, ts=ts + 2, sig=composite(stranger, standin.member_input_v2(room_id, device.id, kem, sig_pk, "c2VhbGVk", None, ts + 2)))
        self.assertEqual(self.client.call("PUT", path, by_stranger, device)[1]["error"], "bad_record_signature")
        # A bare Ed25519 signature on a record with keys of suite 3 is no composite one.
        bare = dict(good, ts=ts + 3, sig=device.sign(standin.member_input_v2(room_id, device.id, kem, sig_pk, "c2VhbGVk", None, ts + 3)))
        self.assertEqual(self.client.call("PUT", path, bare, device)[1]["error"], "invalid_sig")

    def test_the_signature_key_bundle_must_hold_the_device_and_the_bundles_must_be_the_right_size(self):
        room_id, invite = self.room()
        device = Key()
        kem, sig_pk = bundles(device)
        path = "/rooms/%s/members/%s" % (room_id, device.id)
        other = Key()
        _, others_pk = bundles(other)
        self.assertEqual(self.client.call("PUT", path, self.record(room_id, invite, device, kem, others_pk), device)[1]["error"], "invalid_sig_pk")
        self.assertEqual(self.client.call("PUT", path, self.record(room_id, invite, device, kem[:-4], sig_pk), device)[1]["error"], "invalid_kem")
        short_pk = sig_pk[:-4]
        answer = self.client.call("PUT", path, self.record(room_id, invite, device, kem, short_pk), device)
        self.assertEqual((answer[0], answer[1]["error"], answer[1]["limit"]), (400, "invalid_sig_pk", 3500))

    def test_a_device_keeps_the_keys_it_first_showed(self):
        room_id, invite = self.room()
        status, _, device, kem, sig_pk = self.join(room_id, invite)
        self.assertEqual(status, 200)
        other_kem, _ = bundles(device)
        record = self.record(room_id, invite, device, other_kem, sig_pk, int(time.time() * 1000) + 10)
        answer = self.client.call("PUT", "/rooms/%s/members/%s" % (room_id, device.id), record, device)
        self.assertEqual((answer[0], answer[1]["error"]), (409, "keys_changed"))

    def test_a_knock_of_version_2_is_let_in_with_a_composite_admission(self):
        room_id, invite = self.room()
        _, _, admitter, _, _ = self.join(room_id, invite)
        knocker = Key()
        kem, sig_pk = bundles(knocker)
        ts = int(time.time() * 1000)
        record = {"kem": kem, "sig_pk": sig_pk, "name": "Cleo", "ts": ts,
                  "sig": composite(knocker, standin.member_input_v2(room_id, knocker.id, kem, sig_pk, None, "Cleo", ts))}
        self.assertEqual(self.client.call("PUT", "/rooms/%s/members/%s" % (room_id, knocker.id), record, knocker)[1]["state"], "knocking")
        path = "/rooms/%s/members/%s/admit" % (room_id, knocker.id)
        text = standin.admit_input_v2(room_id, knocker.id, kem, sig_pk)
        self.assertEqual(self.client.call("POST", path, {"admission": admitter.sign(text)}, admitter)[1]["error"], "bad_admission", "a bare signature")
        self.assertEqual(self.client.call("POST", path, {"admission": composite(knocker, text)}, admitter)[1]["error"], "bad_admission", "another key")
        self.assertEqual(self.client.call("POST", path, {"admission": composite(admitter, text)}, admitter)[1]["state"], "member")

    def test_a_service_that_requires_keys_of_suite_3_refuses_a_record_of_version_1_with_426(self):
        self.service.require_kem = True
        room_id, invite = self.room()
        device = Key()
        dh, ts = "ab" * 32, int(time.time() * 1000)
        record = {"dh": dh, "sealed_name": "c2VhbGVk", "ts": ts, "sig": device.sign(standin.member_input(room_id, device.id, dh, "c2VhbGVk", None, ts))}
        answer = self.client.call("PUT", "/rooms/%s/members/%s" % (room_id, device.id), record, device)
        self.assertEqual((answer[0], answer[1]["error"], answer[1]["wire"]), (426, "upgrade_required", 6))
        self.assertEqual(self.join(room_id, invite)[0], 200, "a record of version 2 is taken")

    def test_the_room_view_lists_the_numbers_and_the_member_cap_names_its_limit(self):
        room_id, invite = self.room()
        self.service.limits["members"] = 2
        self.join(room_id, invite)
        self.join(room_id, invite)
        status, answer, _, _, _ = self.join(room_id, invite)
        self.assertEqual((status, answer["error"], answer["limit"]), (409, "room_full", 2))
        view = self.client.call("GET", "/rooms/%s/sync?for=%s" % (room_id, "0" * 64))[1]
        self.assertEqual(view["limits"]["members"], 2)
        self.assertEqual(view["limits"]["key_body_bytes"], 1024 * 1024)
        self.assertEqual(view["limits"]["body_bytes"], 32 * 1024)
        self.assertEqual(view["limits"]["message_body_bytes"], 32 * 1024)
        self.assertEqual(view["limits"]["sealed_chars"], 4096)

    def test_a_body_over_its_limit_is_refused_with_the_number_and_the_default_limits_hold_a_hundred_members(self):
        room_id, invite = self.room()
        _, _, device, _, _ = self.join(room_id, invite)
        self.assertEqual(standin.MAX_MEMBERS, 100)
        self.assertEqual(standin.MAX_KEY_BODY_BYTES, 1024 * 1024)
        # A key for 100 members is about 257 KB: well within the 1 MiB of a key upload.
        key_id = "a" * 32
        members = [device.id] + ["%064x" % n for n in range(1, 100)]
        envelopes = [{"recipient": m, "sealed": b64(os.urandom(1800))} for m in members]
        body = {"key_id": key_id, "epoch": 1, "members": members,
                "sig": composite(device, standin.key_input_v2(room_id, key_id, 1, members)), "envelopes": envelopes}
        status, answer = self.client.call("POST", "/rooms/%s/keys" % room_id, body, device)
        self.assertEqual((status, answer.get("error")), (400, "unknown_recipient"), "the others are not members, but the size passed")
        # A sealed copy past the field limit, and a message body past its limit.
        self.service.limits["key_body_bytes"] = 2000
        status, answer = self.client.call("POST", "/rooms/%s/keys" % room_id, body, device)
        self.assertEqual((status, answer["error"], answer["limit"]), (413, "body_too_large", 2000))
        self.service.limits["message_body_bytes"] = 1000
        message = {"id": "b" * 32, "key_id": key_id, "body": b64(os.urandom(2000)), "sig": composite(device, "x")}
        status, answer = self.client.call("POST", "/rooms/%s/messages" % room_id, message, device)
        self.assertEqual((status, answer["error"], answer["limit"]), (413, "body_too_large", 1000))

    def test_an_announcement_of_a_device_of_version_2_is_a_composite_signature(self):
        room_id, invite = self.room()
        _, _, device, _, _ = self.join(room_id, invite)
        node, ticket = "1" * 64, "endpoint" + "f" * 40
        path, server = "/rooms/%s/peers" % room_id, self.url.split("//")[1]
        body = {"node_id": node, "ticket": ticket, "device": device.id, "sig": composite(device, standin.peer_input(server, room_id, node, ticket))}
        self.assertEqual(self.client.call("POST", path, body, device)[0], 200)
        bare = dict(body, sig=device.sign(standin.peer_input(server, room_id, node, ticket)))
        self.assertEqual(self.client.call("POST", path, bare, device)[1]["error"], "invalid_sig")
        altered = dict(body, sig=composite(device, standin.peer_input(server, room_id, node, ticket + "x")))
        self.assertEqual(self.client.call("POST", path, altered, device)[1]["error"], "bad_peer_signature")


class Plain(unittest.TestCase):
    def test_a_composite_signature_has_two_parts_and_nothing_else_is_one(self):
        self.assertEqual(standin.split_sig("ab" * 64 + ".QUJDRA=="), ("ab" * 64, "QUJDRA=="))
        for bad in ("", "ab" * 64, "ab" * 64 + ".", "ab" * 63 + ".QUJDRA==", "zz" * 64 + ".QUJDRA==", "ab" * 64 + ".!!!!"):
            self.assertIsNone(standin.split_sig(bad), bad)

    def test_the_texts_of_version_2_have_their_labels_and_the_bundles_where_version_1_had_dh(self):
        self.assertEqual(standin.member_input_v2("r", "d", "k", "p", "s", None, 5), "azmeet/v2/member\nr\nd\nk\np\ns\n\n5")
        self.assertEqual(standin.proof_input_v2("r", "d", "k", "p"), "azmeet/v2/proof\nr\nd\nk\np")
        self.assertEqual(standin.admit_input_v2("r", "d", "k", "p"), "azmeet/v2/admit\nr\nd\nk\np")
        self.assertEqual(standin.key_input_v2("r", "k", 2, ["b", "a"]), "azmeet/v2/key\nr\nk\n2\na,b")
        self.assertEqual(standin.peer_input("s", "r", "n", "t"), "azmeet/v3/peer\ns\nr\nn\nt")


if __name__ == "__main__":
    unittest.main()
