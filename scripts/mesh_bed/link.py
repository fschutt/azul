#!/usr/bin/env python3
"""The wire between the three servers of the mesh bed. One process on each server.

Every program of the bed listens on a loopback address of its server only (127.0.1.1, .2, .3 for n1, n2, n3). This program is the only
thing that listens on the public address: one port, TLS 1.3 with a certificate of the bed's own authority on both sides. On server n1 it
also listens on 127.0.1.2 and 127.0.1.3, on the ports of the bed; what connects there goes over the TLS link to n2 or n3 and arrives
there from the source address 127.0.1.1. So each program sees its peers under their own addresses, as on a real network.

It is the place where the bed breaks the network, since nobody is root. FAULTS (a file, read again when it changes):
  {"stall": ["n2"]}     bytes to and from n2 stop, both ways, and connections stay open: a network that drops every packet. When the
                        name goes, held bytes move on, as TCP sends them again. New connections open and get no byte.
  {"refuse": ["n2"]}    connections to n2 are closed at once: a machine that is there and has no program on the port.
  {"delay_ms": 40}      every piece of bytes waits this long.
  {"ssh": true}         the faults hold for the ssh of the owner too (port "ssh" of the config): the whole machine is not there.
A fault holds for the ports in "faulty" of the config. The ssh port of the test driver never takes one.

  link.py CONFIG        runs until it gets SIGTERM
"""
import asyncio
import json
import os
import signal
import ssl
import sys

PIECE = 64 * 1024


class Link:
    def __init__(self, path):
        self.dir = os.path.dirname(os.path.abspath(path))
        with open(path) as f:
            c = json.load(f)
        self.me, self.nodes, self.port = c["me"], c["nodes"], c["port"]
        self.ports, self.faulty = set(c["ports"]), set(c["faulty"])
        self.faults_file = os.path.join(self.dir, "faults.json")
        self.ssh = c["ssh"]
        self.faults, self.stamp = {}, None
        self.changed = asyncio.Event()
        self.server_tls = self.tls(ssl.PROTOCOL_TLS_SERVER)
        self.client_tls = self.tls(ssl.PROTOCOL_TLS_CLIENT)
        self.count = {"in": 0, "out": 0, "refused": 0, "stalled": 0}

    def tls(self, side):
        t = ssl.SSLContext(side)
        t.minimum_version = ssl.TLSVersion.TLSv1_3
        t.load_cert_chain(os.path.join(self.dir, "link.crt"), os.path.join(self.dir, "link.key"))
        t.load_verify_locations(os.path.join(self.dir, "ca.crt"))
        t.verify_mode = ssl.CERT_REQUIRED
        if side == ssl.PROTOCOL_TLS_CLIENT:
            t.check_hostname = True
        return t

    async def watch(self):
        while True:
            try:
                st = os.stat(self.faults_file)
                stamp = (st.st_mtime_ns, st.st_size)
            except FileNotFoundError:
                stamp = None
            if stamp != self.stamp:
                try:
                    with open(self.faults_file) as f:
                        self.faults = json.load(f) if stamp else {}
                    self.stamp = stamp
                    self.changed.set()
                    self.changed = asyncio.Event()
                    print("faults", json.dumps(self.faults), flush=True)
                except (ValueError, FileNotFoundError):
                    pass  # half written: the next look reads it again
            await asyncio.sleep(0.05)

    def takes(self, port):
        return port in self.faulty or (port == self.ssh and self.faults.get("ssh", False))

    def is_stalled(self, peer, port):
        return self.takes(port) and peer in self.faults.get("stall", ())

    async def gate(self, peer, port):
        """Waits while the peer is stalled."""
        said = False
        while self.is_stalled(peer, port):
            if not said:
                self.count["stalled"] += 1
                said = True
            await self.changed.wait()
        delay = self.faults.get("delay_ms", 0) if self.takes(port) else 0
        if delay:
            await asyncio.sleep(delay / 1000)

    async def pump(self, reader, writer, peer, port):
        try:
            while True:
                data = await reader.read(PIECE)
                await self.gate(peer, port)
                if not data:
                    break
                writer.write(data)
                await writer.drain()
            if writer.can_write_eof():
                writer.write_eof()
        except (ConnectionError, OSError, ssl.SSLError):
            writer.transport.abort()

    async def both(self, a, b, peer, port):
        """Two pumps. TLS has no half close, so the end of either direction ends the connection once the other had a second to finish."""
        tasks = [asyncio.create_task(self.pump(a[0], b[1], peer, port)), asyncio.create_task(self.pump(b[0], a[1], peer, port))]
        try:
            await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
            await self.gate(peer, port)
            await asyncio.wait(tasks, timeout=1)
        finally:
            for t in tasks:
                t.cancel()
            for w in (a[1], b[1]):
                w.close()

    async def outgoing(self, peer, port, reader, writer):
        self.count["out"] += 1
        try:
            if self.takes(port) and peer in self.faults.get("refuse", ()):
                self.count["refused"] += 1
                writer.transport.abort()
                return
            await self.gate(peer, port)
            far = await asyncio.wait_for(asyncio.open_connection(self.nodes[peer]["ip"], self.port, ssl=self.client_tls, server_hostname=peer + ".mesh-bed", limit=4 * PIECE), 15)
            far[1].write(b"%d\n" % port)
            await self.both((reader, writer), far, peer, port)
        except (OSError, asyncio.TimeoutError, ssl.SSLError) as e:
            print("out", peer, port, type(e).__name__, e, flush=True)
            writer.transport.abort()

    async def incoming(self, reader, writer):
        self.count["in"] += 1
        peer = "?"
        try:
            names = [v for k, v in writer.get_extra_info("peercert").get("subjectAltName", ()) if k == "DNS"]
            peer = names[0].split(".")[0] if names else "?"
            port = int((await asyncio.wait_for(reader.readline(), 10)).strip() or b"0")
            if peer not in self.nodes or peer == self.me or port not in self.ports:
                print("in refused", peer, port, flush=True)
                writer.close()
                return
            await self.gate(peer, port)
            near = await asyncio.open_connection(self.nodes[self.me]["lo"], port, local_addr=(self.nodes[peer]["lo"], 0), limit=4 * PIECE)
            await self.both((reader, writer), near, peer, port)
        except (OSError, ValueError, asyncio.TimeoutError, ssl.SSLError):
            writer.transport.abort()

    async def run(self):
        stop = asyncio.Event()
        for s in (signal.SIGTERM, signal.SIGINT):
            asyncio.get_running_loop().add_signal_handler(s, stop.set)
        await asyncio.start_server(self.incoming, self.nodes[self.me]["ip"], self.port, ssl=self.server_tls, limit=4 * PIECE, backlog=1024)
        for peer, where in self.nodes.items():
            if peer == self.me:
                continue
            for port in self.ports:
                def on(reader, writer, peer=peer, port=port):
                    return self.outgoing(peer, port, reader, writer)
                await asyncio.start_server(on, where["lo"], port, limit=4 * PIECE, backlog=1024)
        watching = asyncio.create_task(self.watch())
        print("link up", self.me, flush=True)
        await stop.wait()
        watching.cancel()
        print("link down", json.dumps(self.count), flush=True)


asyncio.run(Link(sys.argv[1]).run())
