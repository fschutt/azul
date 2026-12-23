#!/usr/bin/env python3
"""client.py HOST PORT USER PASSWORD DATABASE: a PostgreSQL client of the standard library alone, for the network between two guests: password (SCRAM), a
table, an insert, a query, an error. Prints one line for each."""
import base64, hashlib, hmac, os, socket, struct, sys

host, port, user, password, database = sys.argv[1:6]
s = socket.create_connection((host, int(port)), timeout=20)


def send(kind, body):
    s.sendall(kind + struct.pack("!i", len(body) + 4) + body)


def exactly(n):
    b = b""
    while len(b) < n:
        part = s.recv(n - len(b))
        if not part:
            sys.exit("the server hung up")
        b += part
    return b


def message():
    kind = exactly(1)
    return kind, exactly(struct.unpack("!i", exactly(4))[0] - 4)


def error(body):
    return {part[:1].decode(): part[1:].decode() for part in body.split(b"\0") if part}


def scram(body):
    """RFC 7677"""
    if b"SCRAM-SHA-256\0" not in body:
        sys.exit("the server wants another method")
    first = "n=,r=" + base64.b64encode(os.urandom(18)).decode()
    send(b"p", b"SCRAM-SHA-256\0" + struct.pack("!i", len(first) + 3) + b"n,," + first.encode())
    _, body = message()
    told = body[4:].decode()
    fields = dict(part.split("=", 1) for part in told.split(","))
    salted = hashlib.pbkdf2_hmac("sha256", password.encode(), base64.b64decode(fields["s"]), int(fields["i"]))
    sign = lambda key, text: hmac.new(key, text, "sha256").digest()
    last = "c=biws,r=" + fields["r"]
    all_of_it = f"{first},{told},{last}".encode()
    key = sign(salted, b"Client Key")
    proof = bytes(a ^ b for a, b in zip(key, sign(hashlib.sha256(key).digest(), all_of_it)))
    send(b"p", (last + ",p=" + base64.b64encode(proof).decode()).encode())
    _, body = message()
    if body[4:] != b"v=" + base64.b64encode(sign(sign(salted, b"Server Key"), all_of_it)):
        sys.exit("the server does not know the password")


def query(text):
    send(b"Q", text.encode() + b"\0")
    rows, done, failed = [], None, None
    while True:
        kind, body = message()
        if kind == b"D":
            at, row = 2, []
            for _ in range(struct.unpack("!h", body[:2])[0]):
                n = struct.unpack("!i", body[at:at + 4])[0]
                row.append(None if n < 0 else body[at + 4:at + 4 + n].decode())
                at += 4 + max(n, 0)
            rows.append(row)
        elif kind == b"C":
            done = body[:-1].decode()
        elif kind == b"E":
            failed = error(body)["C"]
        elif kind == b"Z":
            return failed or done, rows


words = struct.pack("!i", 196608) + b"user\0" + user.encode() + b"\0database\0" + database.encode() + b"\0\0"
s.sendall(struct.pack("!i", len(words) + 4) + words)
while True:
    kind, body = message()
    if kind == b"E":
        sys.exit("refused: " + error(body)["C"])
    if kind == b"R" and struct.unpack("!i", body[:4])[0] == 10:
        scram(body[4:])
        print("password: ok")
    if kind == b"Z":
        break
print(*query("create temp table t(i integer primary key, s text)"))
print(*query("insert into t select g, 'row ' || g from generate_series(1, 1000) g"))
print(*query("select count(*), sum(i), max(s) from t"))
print(*query("select repeat('x', 1000000)")[:1], len(query("select repeat('x', 1000000)")[1][0][0]))
print(*query("insert into t values (1, 'again')"))
print(*query("select 'still here'"))
