// Runs client.js as a page of the site would, against a real listener: node client_page_test.js CLIENT PORT CASE [TOKEN]. It has a WebSocket of its own (the
// one of node cannot say another Host and Origin), so that the server sees what a browser sends.
'use strict';
const net = require('net'), fs = require('fs'), crypto = require('crypto'), assert = require('assert');
const [client, port, name, token] = process.argv.slice(2);
const HOST = 'blog.example.org';
const sockets = [];
class Page {
  constructor(url, protocols) {
    assert.strictEqual(url, 'ws://' + HOST + '/_azl/line');
    sockets.push(this);
    this.readyState = 0;
    this.protocols = protocols;
    this.held = Buffer.alloc(0);
    this.code = 1006;
    this.socket = net.connect(Number(port), '127.0.0.1', () => {
      this.socket.write(`GET /_azl/line HTTP/1.1\r\nHost: ${HOST}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nOrigin: http://${HOST}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: ${crypto.randomBytes(16).toString('base64')}\r\nSec-WebSocket-Protocol: ${protocols.join(', ')}\r\n\r\n`);
    });
    this.socket.on('data', (bytes) => { this.held = Buffer.concat([this.held, bytes]); this.take(); });
    this.socket.on('error', () => {});
    this.socket.on('close', () => { this.readyState = 3; this.onclose({ code: this.code }); });
  }
  take() {
    if (this.readyState === 0) {
      const end = this.held.indexOf('\r\n\r\n');
      if (end < 0) return;
      const head = this.held.toString('latin1', 0, end);
      this.held = this.held.subarray(end + 4);
      if (!head.startsWith('HTTP/1.1 101 ')) return this.socket.destroy();
      this.readyState = 1;
    }
    while (this.held.length >= 2) {
      let len = this.held[1], at = 2;
      if (len === 126) { if (this.held.length < 4) return; len = this.held.readUInt16BE(2); at = 4; }
      else if (len === 127) { if (this.held.length < 10) return; len = Number(this.held.readBigUInt64BE(2)); at = 10; }
      if (this.held.length < at + len) return;
      const kind = this.held[0] & 15, body = Uint8Array.from(this.held.subarray(at, at + len));
      this.held = this.held.subarray(at + len);
      if (kind === 2) this.onmessage({ data: body.buffer });
      else if (kind === 8) { this.code = (body[0] << 8) | body[1]; this.frame(8, body); this.socket.end(); }
      else if (kind === 9) this.frame(10, body);
    }
  }
  frame(kind, body) {
    const mask = crypto.randomBytes(4), head = body.length < 126 ? Buffer.from([128 | kind, 128 | body.length]) : body.length < 65536 ? Buffer.from([128 | kind, 254, body.length >> 8, body.length & 255]) : Buffer.concat([Buffer.from([128 | kind, 255, 0, 0, 0, 0]), Buffer.from([body.length >>> 24, (body.length >> 16) & 255, (body.length >> 8) & 255, body.length & 255])]);
    this.socket.write(Buffer.concat([head, mask, Buffer.from(body).map((byte, at) => byte ^ mask[at % 4])]));
  }
  send(bytes) { this.frame(2, bytes); }
  close(code) { if (this.readyState === 1) { this.readyState = 2; this.code = code; this.frame(8, Uint8Array.from([code >> 8, code & 255])); } }
}
let asked = 0;
globalThis.self = globalThis;
globalThis.location = { protocol: 'http:', host: HOST };
globalThis.WebSocket = Page;
globalThis.fetch = async (path, init) => {
  assert.strictEqual(path + ' ' + init.method + ' ' + init.credentials, '/_azl/auth/token POST same-origin');
  asked += 1;
  if (!token) return { status: 404, ok: false };
  return { status: 200, ok: true, json: async () => ({ signedIn: true, token: asked === 1 && token.includes('/') ? token.split('/')[0] : token.split('/').pop(), expiresIn: 900 }) };
};
require('vm').runInThisContext(fs.readFileSync(client, 'utf8'), { filename: client });
const line = globalThis.azl.line;
const bytes = (text) => new TextEncoder().encode(text), text = (all) => new TextDecoder().decode(all);
const rejects = async (promise, code) => { const error = await promise.then(() => null, (error) => error); assert.ok(error && error.code === code, `${error && error.code} is not ${code}`); return error; };
async function all(stream) { const out = []; for (let piece; (piece = await stream.read());) out.push(Buffer.from(piece)); return Buffer.concat(out); }

const cases = {
  async everything() {
    // Nothing is opened before something needs it, and all at once share one socket.
    assert.strictEqual(sockets.length, 0);
    const sql = line.open({ kind: 'sql' });
    const [kinds, answer, greeting] = await Promise.all([line.kinds(), line.call('echo', { a: 5 }), sql.read()]);
    assert.deepStrictEqual(kinds, ['sql', 'call', 'tcp', 'udp', 'mail']);
    assert.deepStrictEqual(answer, { a: 5 });
    assert.strictEqual(greeting[4], 10);
    assert.strictEqual(sockets.length, 1);
    assert.deepStrictEqual(sockets[0].protocols, ['azl.v1']);
    // More bytes than the credit, both ways, on two streams at the same time.
    const large = crypto.randomBytes(700000);
    const echo = async () => { const stream = line.open({ kind: 'tcp', name: 'far' }); const [got] = await Promise.all([all(stream), stream.write(large).then(() => stream.end())]); await stream.closed; return got; };
    const [one, two] = await Promise.all([echo(), echo()]);
    assert.ok(one.equals(large) && two.equals(large));
    // Datagrams, whole.
    const udp = line.open({ kind: 'udp', name: 'time' });
    await udp.write(bytes('ping'));
    assert.strictEqual(text(await udp.read()), 'ping');
    udp.cancel();
    assert.strictEqual(await udp.read(), null);
    // Refusals have their codes, wherever one looks.
    const denied = line.open({ kind: 'tcp', name: 'other' });
    await rejects(denied.opened, 'AZ_DENIED');
    await rejects(denied.read(), 'AZ_DENIED');
    await rejects(denied.closed, 'AZ_DENIED');
    await rejects(denied.write(bytes('x')), 'AZ_DENIED');
    await rejects(line.call('other', {}), 'AZ_DENIED');
    await rejects(line.mail({ to: 'victim@example.com', text: 'x' }), 'AZ_DENIED');
    await line.mail({ to: 'office@blog.example', subject: 'from a script', text: 'x' });
  },
  async php() {
    const far = await line.php('tcp', 'localhost', Number(token.split(':')[1]));
    far.write(bytes('hel'));
    far.write(bytes('lo'));
    let got = '';
    while (got.length < 5) got += text(await far.read());
    assert.strictEqual(got, 'hello');
    far.close();
    far.close();
    await rejects(line.php('tcp', '169.254.169.254', 80), 'AZ_DENIED');
    const db = await line.php('mysql', 'db.internal', 3306);
    assert.strictEqual((await db.read())[4], 10);
    const mail = async (given) => { const stream = await line.php('mail', '', 0); stream.write(bytes(JSON.stringify(given))); const answer = JSON.parse(text(await stream.read())); assert.strictEqual(await stream.read(), null); return answer; };
    // As PHPMailer writes it: a coded subject, a coded text.
    assert.deepStrictEqual(await mail({ to: 'The office <office@blog.example>', subject: '=?UTF-8?Q?Gr=C3=BC=C3=9Fe_an?= =?utf-8?B?IGFsbGU=?=', body: 'eins =3D zwei=\r\n drei', headers: 'From: x@y.example\r\nReply-To: Ann <ann@mail.example>\r\nContent-Type: text/html; charset=UTF-8\r\nContent-Transfer-Encoding: quoted-printable' }), { ok: true });
    assert.strictEqual((await mail({ to: 'victim@example.com', subject: 'a', body: 'b', headers: '' })).code, 'AZ_DENIED');
    assert.strictEqual((await mail({ to: 'office@blog.example', subject: 'a', body: 'b', headers: 'Bcc: victim@example.com' })).code, 'AZ_BAD_REQUEST');
    assert.strictEqual((await mail({ to: 'office@blog.example', subject: 'a', body: 'b', headers: 'Content-Type: multipart/mixed; boundary=x' })).code, 'AZ_BAD_REQUEST');
  },
  async token() {
    // The first token has ended already: the script gets another one and the caller sees nothing of it.
    const answer = await line.call('who', {});
    assert.deepStrictEqual([answer, sockets.length, asked], [{ signed_in: true }, 2, 2]);
  },
  async off() {
    const stream = line.open({ kind: 'tcp', name: 'far' });
    await stream.opened;
    console.log('open');
    await rejects(stream.read(), 'AZ_OFF');
    await rejects(line.call('echo', {}), 'AZ_OFF');
    assert.strictEqual(sockets.length, 1);
  },
};
cases[name]().then(() => { console.log('ok'); process.exit(0); }, (error) => { console.error(error); process.exit(1); });
