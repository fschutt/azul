#!/usr/bin/env python3
"""AzChat peer to peer, end to end: two devices chat in one sealed conversation and the messages go over iroh, not through the
meetings service.

The meetings service is the stand-in of scripts/meet_standin.py (the Worker's API, in memory) with the Worker's CHAT_OVER_PEERS
switch on: it carries the introductions, the members and the room keys, and refuses every message post and read (410), so a
message that arrives went over a direct connection between the two apps. Each AzChat runs headless under its debug server
(`AZ_BACKEND=headless`, `AZ_DEBUG=<port>`) with its own data folder and identity file, the relay off (the devices find each other
on this machine). Ada's debug port is --debug-port, Ben's the next one.

    1. Ada makes a team and reads the invite link of its first channel (`azchat_link`); the stand-in lists her chat-only ticket on the
       rendezvous of the room, signed by her device; her window says that nobody else has joined, until Ben has;
    2. Ben pastes the link into Join by link; both devices connect (`AZCHAT_PEER_CONNECTED`, `peers` of `azchat_state` is 1), and Ben's
       window shows the team by its name: Ada's device told it to the newcomer; each sees the other as here;
    3. Ada writes: Ben's list shows it and his log has `AZCHAT_PEER_TOOK` (a record taken in from the connection; it shows when the
       room key is there, which can be a moment later); Ben answers and Ada sees it the same way; while Ada writes Ben is told so; Ada
       makes a second channel and Ben has it without a link;
    4. the stand-in holds no message: nothing could have come through it;
    5. Ben's app stops; Ada writes again; Ben's app starts again on the same data folder and identity file: the two connect again
       and Ben's list shows the message he missed (it came from Ada's device when they met: the list of records each holds);
    6. screenshots of both windows (--out), the apps stop.

Usage (from the azul repository, with the QA build of AzChat; scripts/ci/azchat_p2p_proof.sh builds it and runs this):

    python3 scripts/azchat_p2p_proof.py --bin demo-out/apps/AzChat-e2e-linux [--out <dir>] [--debug-port 8781] [--timeout 240]

AzChat has to be a test build (`--features test-hooks`, which the QA build has): the build for users ignores AZCHAT_IDENTITY_FILE.
`pip install cryptography` lets the stand-in check the signatures; without it nothing is checked and the stand-in says so.
"""

import json
import os
import re
import shutil
import sys
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import azlin_e2e as e2e  # noqa: E402
import meet_standin  # noqa: E402
from azlin_e2e import Failure  # noqa: E402

P = "#__azchat_"
TEST_BUILD = b"AZLIN-BUILD-MARKER:test-hooks"
SIZE = "1280x800"


def log(line):
    print("[azchat-p2p] %s" % line, flush=True)


def state(app):
    """What `azchat_state` answers (one JSON object: spaces, current, listed, peers, ...)."""
    answer = app.op("azchat_state")
    for found in e2e.dicts(answer):
        if "listed" in found and "peers" in found:
            return found
    raise Failure("%s: azchat_state answered %s" % (app.tag, json.dumps(answer)[:300]))


def link_of(app):
    """The invite link of the conversation the app has open (`azchat_link`)."""
    answer = app.op("azchat_link")
    for found in e2e.dicts(answer):
        if isinstance(found.get("link"), str):
            return found["link"]
    raise Failure("%s: azchat_link answered %s" % (app.tag, json.dumps(answer)[:300]))


def start_app(who, log_tag, binary, port, url, logs, args):
    """One AzChat of `who` (its data folder and identity file are named by it, so a second start is the same device); its output goes
    to `<log_tag>.stdout`."""
    data = os.path.join(logs, "%s-data" % who)
    os.makedirs(data, exist_ok=True)
    env = {name: "" for name in os.environ if name.startswith("AZCHAT_")}
    env.update({
        "AZCHAT_SERVER": url,
        "AZCHAT_RELAY": "off",
        "AZCHAT_IDENTITY_FILE": os.path.join(logs, "%s.identity" % who),
        "AZLIN_DATA": data,
        "AZ_LOG": "off",
    })
    flags = ["--data-dir", data, "--size", SIZE, "--language", "en", "--theme", "flora", "--mode", "light"]
    return e2e.App(log_tag, binary, flags, port, logs, args.timeout, extra_env=env)


def shown(app, text):
    return any(text in t for t in app.texts())


def send(app, text):
    app.text_input(P + "composer-field", text)
    app.key("Return")


def wait_peers(apps, wanted, what):
    for app in apps:
        app.until("%s: %s has %d peer(s)" % (what, app.tag, wanted), lambda app=app: state(app)["peers"] >= wanted, interval=0.5)


def standin_peers(url, room):
    with urllib.request.urlopen("%s/rooms/%s/peers" % (url, room), timeout=5) as response:
        return json.loads(response.read().decode("utf-8") or "{}").get("peers") or []


def body(args, logs, out):
    binary = e2e.find_binary("AzChat", args.bin, "AZCHAT_BIN")
    with open(binary, "rb") as program:
        if TEST_BUILD not in program.read():
            raise Failure("%s is no test build, so it ignores AZCHAT_IDENTITY_FILE: cargo build -p azlin-chat --features test-hooks" % binary)
    server, url = meet_standin.start(0, 120, os.path.join(logs, "standin.jsonl"), "127.0.0.1")
    service = server.service
    service.chat_over_peers = True
    log("meetings service stand-in at %s, chat over the peers only" % url)
    port_a, port_b = args.debug_port, args.debug_port + 1
    ada = start_app("ada", "ada", binary, port_a, url, logs, args)
    ben = start_app("ben", "ben", binary, port_b, url, logs, args)
    try:
        for app in (ada, ben):
            app.until("%s: its identity" % app.tag, lambda app=app: app.last("AZCHAT_IDENTITY"))
            app.until("%s: its meeting service" % app.tag, lambda app=app: app.last("AZCHAT_SERVER"))
            log("%s is up, its meeting service is %s" % (app.tag, app.last("AZCHAT_SERVER")))

        # 1. Ada makes a team.
        ada.click(P + "rail-add")
        ada.until("Ada: the menu of the plus", lambda: ada.has(P + "item-new-team"))
        ada.click(P + "item-new-team")
        ada.until("Ada: the form of a new team", lambda: ada.has(P + "new-screen"))
        ada.text_input(P + "new-name", "p2p-proof")
        ada.click(P + "new-create")
        ada.until("Ada: the team is open", lambda: state(ada)["team"] == "p2p-proof" and state(ada)["current"] == "general")
        link = link_of(ada)
        found = re.match(r"azlin://chat/([0-9a-z]+)#", link)
        if not found:
            raise Failure("the link of the channel is no chat link")
        room = found.group(1)
        ada.until("Ada: her endpoint is bound", lambda: ada.last("AZCHAT_PEER_ENDPOINT"))
        ada.until("Ada: her ticket is on the rendezvous", lambda: standin_peers(url, room))
        for peer in standin_peers(url, room):
            if not (peer.get("chat_only") and peer.get("device") and peer.get("sig")):
                raise Failure("the announcement is not chat-only and signed: %s" % json.dumps(peer))
        ada.until("Ada: she is told that nobody else is there, with the way to invite", lambda: ada.has(P + "alone") and ada.has(P + "alone-invite"))
        log("Ada's chat-only ticket is on the rendezvous of %s, signed by her device" % room[:8])

        # 2. Ben joins by the link.
        ben.click(P + "rail-add")
        ben.until("Ben: the menu of the plus", lambda: ben.has(P + "item-join-by-link"))
        ben.click(P + "item-join-by-link")
        ben.until("Ben: the join form", lambda: ben.has(P + "join-screen"))
        ben.text_input(P + "join-field", link)
        ben.click(P + "join-run")
        ben.until("Ben: the conversation is open", lambda: state(ben)["reading"] == "conversation" and state(ben)["spaces"] == 1)
        wait_peers((ada, ben), 1, "the first connection")
        for app in (ada, ben):
            if not app.printed("AZCHAT_PEER_CONNECTED"):
                raise Failure("%s printed no AZCHAT_PEER_CONNECTED" % app.tag)
        log("the two devices are connected")
        ben.until("Ben: the team has its name", lambda: state(ben)["team"] == "p2p-proof" and state(ben)["current"] == "general")
        for app in (ada, ben):
            app.until("%s: the other one is here" % app.tag, lambda app=app: state(app)["here"] == 1)
        ada.until("Ada: the word that nobody is there is gone", lambda: not ada.has(P + "alone"))
        log("Ben has the team by its name, each sees the other as here")

        # 3. Ada writes, Ben answers.
        send(ada, "hello from Ada")
        ben.until("Ben: Ada's message", lambda: shown(ben, "hello from Ada"))
        if not ben.printed("AZCHAT_PEER_TOOK"):
            raise Failure("Ben's log has no AZCHAT_PEER_TOOK: the message did not come over the connection")
        send(ben, "hello from Ben")
        ada.until("Ada: Ben's message", lambda: shown(ada, "hello from Ben"))
        if not ada.printed("AZCHAT_PEER_TOOK"):
            raise Failure("Ada's log has no AZCHAT_PEER_TOOK: the message did not come over the connection")
        log("both messages arrived over the connection")
        ada.text_input(P + "composer-field", "not sent yet")
        ben.until("Ben: Ada writes", lambda: state(ben)["writes"] == 1)
        ben.until("Ben: Ada no longer writes", lambda: state(ben)["writes"] == 0)
        ada.key("Return")
        ben.until("Ben: what Ada wrote", lambda: shown(ben, "not sent yet"))
        ada.click(P + "add-text")
        ada.until("Ada: the form of a new channel", lambda: ada.has(P + "new-screen"))
        ada.text_input(P + "new-name", "second")
        ada.click(P + "new-create")
        ada.until("Ada: the channel is open", lambda: state(ada)["current"] == "second")
        ben.until("Ben: the second channel is in his column", lambda: state(ben)["spaces"] == 2 and shown(ben, "second"))
        log("Ben was told that Ada writes, and has the channel she made")
        ada.click(P + "row-0")
        ada.until("Ada: general again", lambda: state(ada)["current"] == "general")

        # 4. The service holds no message.
        if any(r.messages for r in service.rooms.values()):
            raise Failure("the meetings service holds a message: it did not go over the peers alone")
        log("the meetings service holds no message")
        ada.screenshot(os.path.join(out, "azchat-p2p-ada.png"))
        ben.screenshot(os.path.join(out, "azchat-p2p-ben.png"))

        # 5. Ben is away; Ada writes; Ben comes back and catches up from Ada's device.
        ben.stop()
        send(ada, "written while Ben was away")
        ada.until("Ada: her own message", lambda: shown(ada, "written while Ben was away"))
        time.sleep(1.0)
        ben = start_app("ben", "ben-again", binary, port_b, url, logs, args)
        ben.until("Ben: his identity", lambda: ben.last("AZCHAT_IDENTITY"))
        ben.until("Ben: the conversation is read again", lambda: state(ben)["spaces"] == 2)
        wait_peers((ada, ben), 1, "the connection after Ben came back")
        ben.until("Ben: the message he missed", lambda: shown(ben, "written while Ben was away"))
        log("Ben came back and caught up from Ada's device")
        ben.screenshot(os.path.join(out, "azchat-p2p-ben-again.png"))
        return True
    finally:
        for app in (ada, ben):
            app.stop()
        server.shutdown()
        for name in ("ada", "ben", "ben-again", "standin"):
            for suffix in (".stdout", ".stderr", ".jsonl"):
                path = os.path.join(logs, name + suffix)
                if os.path.exists(path):
                    shutil.copy(path, out)


if __name__ == "__main__":
    e2e.run("azchat-p2p", body, default_port=8781)
