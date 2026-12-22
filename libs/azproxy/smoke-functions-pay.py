#!/usr/bin/env python3
"""A stand-in for a payment company, for smoke-functions.sh.

usage: smoke-functions-pay.py ADDRESS PORT CERT KEY FOLDER
POST /v1/sessions (Authorization: Bearer <FOLDER/pay_key>, fields amount and reference) starts a payment: {"id": ..., "url": ...}.
Every payment is one line of FOLDER/payments. While FOLDER/redirect exists, the answer is a redirect to the address in it.
"""
import http.server
import json
import os
import ssl
import sys
import urllib.parse

address, port, cert, key, folder = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4], sys.argv[5]


class Pay(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, status, value, headers=()):
        body = json.dumps(value).encode()
        self.send_response(status)
        for name, text in headers:
            self.send_header(name, text)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        elsewhere = os.path.join(folder, "redirect")
        if os.path.exists(elsewhere):
            with open(elsewhere) as file:
                return self.reply(307, {}, [("Location", file.read().strip())])
        with open(os.path.join(folder, "pay_key")) as file:
            if self.headers.get("Authorization") != "Bearer " + file.read().strip():
                return self.reply(401, {"error": "key"})
        fields = dict(urllib.parse.parse_qsl(body.decode()))
        path = os.path.join(folder, "payments")
        number = sum(1 for _ in open(path)) + 1 if os.path.exists(path) else 1
        with open(path, "a") as file:
            file.write(json.dumps({"id": f"ps_{number}", "amount": int(fields["amount"]), "reference": fields["reference"]}) + "\n")
        return self.reply(200, {"id": f"ps_{number}", "url": f"https://{self.headers['Host']}/pay/ps_{number}"})


server = http.server.ThreadingHTTPServer((address, port), Pay)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, key)
server.socket = context.wrap_socket(server.socket, server_side=True)
print("ready", flush=True)
server.serve_forever()
