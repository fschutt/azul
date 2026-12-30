#!/usr/bin/env node
// One flow against a meetings service, as a transcript of what it answers: the status of each
// request and the SHAPE of its body (the names and the kinds of the values, never the values).
// This is the flow of version 2 (apps/meet/CRYPTO.md, section 12); meet_contract.mjs is
// the flow of version 1, which a service takes only while it does not require keys of suite 3.
//
//   node scripts/meet_contract_v2.mjs http://127.0.0.1:8790 > stand-in.txt
//   node scripts/meet_contract_v2.mjs http://127.0.0.1:8787 > worker.txt     # the real Worker's dev server
//   diff stand-in.txt worker.txt                                             # nothing: the stand-in answers like it
//
// The flow is the one AzMeet makes (apps/meet/src/service.rs, chatroom.rs): an encrypted
// room with an invite key, a member who holds the link, a knock and its admission, the signed iroh
// announcements, a room key sealed to both, a message, the sync, the leaves; then what a service
// refuses: no signature, a wrong signature, another device's record, a record of version 1 when the
// service requires keys of suite 3, a room that is not there. The requests are signed as CRYPTO.md
// says (Ed25519 through WebCrypto, node 22 and later). A signature of a record is the composite
// `<Ed25519 hex>.<set base64>`. The service checks the Ed25519 part only, so the set here is random
// bytes of the right size, and so are the KEM bundle and the rest of the signature key bundle. They
// are throw-away values and stand for nothing.
//
// Exit code 0 when every answer is what the flow expects (the status of each step is written in
// the script), whichever service it asked.
import { webcrypto as crypto } from 'node:crypto';

const base = (process.argv[2] ?? 'http://127.0.0.1:8790').replace(/\/+$/, '');
const enc = new TextEncoder();
const hex = (bytes) => Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, '0')).join('');
const randomHex = (n) => hex(crypto.getRandomValues(new Uint8Array(n)));
const b64 = (bytes) => Buffer.from(bytes).toString('base64');
const randomBytes = (n) => Buffer.from(crypto.getRandomValues(new Uint8Array(n)));
const sha256Hex = async (data) => hex(await crypto.subtle.digest('SHA-256', typeof data === 'string' ? enc.encode(data) : data));
const lines = (...parts) => parts.map(String).join('\n');

async function newKey() {
  const pair = await crypto.subtle.generateKey({ name: 'Ed25519' }, true, ['sign', 'verify']);
  return { pair, id: hex(await crypto.subtle.exportKey('raw', pair.publicKey)) };
}
const sign = async (key, text) => hex(await crypto.subtle.sign({ name: 'Ed25519' }, key.pair.privateKey, enc.encode(text)));

/** The shape of a JSON value: object keys in order with the kind of each value, arrays by their first element. */
function shape(value) {
  if (value === null) return 'null';
  if (Array.isArray(value)) return value.length === 0 ? '[]' : `[${shape(value[0])}]`;
  if (typeof value === 'object') {
    return `{${Object.keys(value).sort().map((k) => `${k}:${shape(value[k])}`).join(',')}}`;
  }
  return typeof value === 'string' ? 'str' : typeof value;
}

const transcript = [];
let wrong = 0;

/** One request: signed by `device` when given; the answer is recorded and compared to `expect`. */
async function call(label, method, path, { device = null, body = undefined, expect, headers = {}, raw = undefined } = {}) {
  const text = raw ?? (body === undefined ? '' : JSON.stringify(body));
  const bytes = enc.encode(text);
  const h = { ...headers };
  if (body !== undefined) h['content-type'] = 'application/json';
  if (device) {
    const ts = Date.now();
    const pathname = path.split('?')[0];
    h['x-azmeet-device'] = device.id;
    h['x-azmeet-ts'] = String(ts);
    h['x-azmeet-sig'] = await sign(device, lines('azmeet/v2/request', new URL(base).host, method, pathname, ts, await sha256Hex(bytes)));
  }
  const response = await fetch(base + path, { method, headers: h, body: bytes.length ? bytes : undefined });
  let answer = null;
  try {
    answer = await response.json();
  } catch {
    answer = null;
  }
  const line = `${label}: ${method} ${path.split('?')[0].replace(/[0-9a-f]{64}/g, '<key>').replace(/\/rooms\/[0-9a-z-]+/, '/rooms/<room>')} -> ${response.status} ${shape(answer)}`;
  transcript.push(line);
  const ok = Array.isArray(expect) ? expect.includes(response.status) : response.status === expect;
  if (!ok) {
    wrong += 1;
    transcript.push(`   ^ expected ${expect}, answer: ${JSON.stringify(answer).slice(0, 300)}`);
  }
  return { status: response.status, body: answer };
}

const A = await newKey();
const B = await newKey();
const invite = await newKey();
// The bundles of suite 3: the KEM bundle is 1,665 bytes; the signature key bundle is the device's Ed25519 key
// (32 bytes) and 2,592 bytes of ML-DSA-87 key.
const kemA = b64(randomBytes(1665));
const kemB = b64(randomBytes(1665));
const sigPkOf = (key) => b64(Buffer.concat([Buffer.from(key.id, 'hex'), randomBytes(2592)]));
const sigPkA = sigPkOf(A);
const sigPkB = sigPkOf(B);
const dhA = randomHex(32);
// The composite signature of version 2: the Ed25519 signature of the text, a dot, the set (about 4,750 bytes).
const composite = async (key, text) => `${await sign(key, text)}.${b64(randomBytes(4750))}`;
const node = randomHex(32);
const ticket = 'endpoint' + randomHex(40);
const now = () => Date.now();

await call('health', 'GET', '/health', { expect: 200 });

// ---- the room ----
const made = await call('create', 'POST', '/rooms', { body: { invite_key: invite.id }, expect: 201 });
const room = made.body?.room ?? '';
const code = made.body?.code ?? '';
await call('create again by its id', 'POST', '/rooms', { body: { room, invite_key: invite.id }, expect: 200 });
await call('create with a bad invite key', 'POST', '/rooms', { body: { invite_key: 'nope' }, expect: 400 });
await call('look up by id', 'GET', `/rooms/${room}`, { headers: { accept: 'application/json' }, expect: 200 });
await call('look up by code', 'GET', `/rooms/${code}`, { headers: { accept: 'application/json' }, expect: 200 });
await call('look up what is not there', 'GET', '/rooms/00000000000000000000000000', { headers: { accept: 'application/json' }, expect: 404 });

// ---- members: A holds the link, B knocks, A lets B in ----
const sealedA = b64(randomHex(30));
const recordA = async (ts) =>
  ({ kem: kemA, sig_pk: sigPkA, sealed_name: sealedA, ts, sig: await composite(A, lines('azmeet/v2/member', room, A.id, kemA, sigPkA, sealedA, '', ts)), proof: await sign(invite, lines('azmeet/v2/proof', room, A.id, kemA, sigPkA)), wire: 6 });
await call('A joins with the link', 'PUT', `/rooms/${room}/members/${A.id}`, { device: A, body: await recordA(now()), expect: 200 });
await call('A joins again with an older record', 'PUT', `/rooms/${room}/members/${A.id}`, { device: A, body: await recordA(now() - 60_000), expect: 409 });
await call('A joins unsigned', 'PUT', `/rooms/${room}/members/${A.id}`, { body: await recordA(now() + 1), expect: 401 });
await call('B writes A\'s record', 'PUT', `/rooms/${room}/members/${A.id}`, { device: B, body: await recordA(now() + 2), expect: 403 });
const knockTs = now();
const knock = { kem: kemB, sig_pk: sigPkB, name: 'Ben', ts: knockTs, sig: await composite(B, lines('azmeet/v2/member', room, B.id, kemB, sigPkB, '', 'Ben', knockTs)), wire: 6 };
await call('B knocks', 'PUT', `/rooms/${room}/members/${B.id}`, { device: B, body: knock, expect: 200 });
await call('B writes keys that are not his', 'PUT', `/rooms/${room}/members/${B.id}`, { device: B, body: { ...knock, ts: knockTs + 1, sig_pk: sigPkA }, expect: 400 });
await call('B writes another KEM key', 'PUT', `/rooms/${room}/members/${B.id}`, { device: B, body: { ...knock, ts: knockTs + 2, kem: kemA, sig: await composite(B, lines('azmeet/v2/member', room, B.id, kemA, sigPkB, '', 'Ben', knockTs + 2)) }, expect: 409 });
await call('B tries to let himself in', 'POST', `/rooms/${room}/members/${B.id}/admit`, { device: B, body: { admission: await composite(B, lines('azmeet/v2/admit', room, B.id, kemB, sigPkB)) }, expect: 403 });
await call('A lets B in', 'POST', `/rooms/${room}/members/${B.id}/admit`, { device: A, body: { admission: await composite(A, lines('azmeet/v2/admit', room, B.id, kemB, sigPkB)) }, expect: 200 });
await call('A lets B in again', 'POST', `/rooms/${room}/members/${B.id}/admit`, { device: A, body: { admission: await composite(A, lines('azmeet/v2/admit', room, B.id, kemB, sigPkB)) }, expect: 409 });
await call('the members', 'GET', `/rooms/${room}/members`, { expect: 200 });

// ---- the iroh announcements ----
const peerBody = async (sig) => ({ node_id: node, ticket, name: 'Guest', device: A.id, sig: sig ?? (await composite(A, lines('azmeet/v3/peer', new URL(base).host, room, node, ticket))) });
await call('A announces', 'POST', `/rooms/${room}/peers`, { device: A, body: await peerBody(), expect: 200 });
await call('an announcement without a signature', 'POST', `/rooms/${room}/peers`, { body: await peerBody(), expect: 401 });
await call('an announcement with another signature', 'POST', `/rooms/${room}/peers`, { device: A, body: await peerBody(`${'0'.repeat(128)}.${b64(randomBytes(4750))}`), expect: 401 });
await call('an announcement that is no ticket', 'POST', `/rooms/${room}/peers`, { device: A, body: { ...(await peerBody()), ticket: 'has a space' }, expect: 400 });
await call('the peers', 'GET', `/rooms/${room}/peers`, { expect: 200 });
await call('the peers but one', 'GET', `/rooms/${room}/peers?except=${node}`, { expect: 200 });
await call('B takes A\'s endpoint off', 'DELETE', `/rooms/${room}/peers/${node}`, { device: B, expect: 403 });

// ---- the room key ----
const keyId = randomHex(16);
const members = [A.id, B.id].sort();
const keyBody = async (id, epoch) => ({
  key_id: id,
  epoch,
  members,
  sig: await composite(A, lines('azmeet/v2/key', room, id, epoch, members.join(','))),
  // one envelope of suite 3 for each member: about 1,800 bytes
  envelopes: [{ recipient: A.id, sealed: b64(randomBytes(1800)) }, { recipient: B.id, sealed: b64(randomBytes(1800)) }],
});
await call('A posts a key', 'POST', `/rooms/${room}/keys`, { device: A, body: await keyBody(keyId, 1), expect: 201 });
await call('A posts it again', 'POST', `/rooms/${room}/keys`, { device: A, body: await keyBody(keyId, 1), expect: 200 });
await call('the keys for B', 'GET', `/rooms/${room}/keys?for=${B.id}`, { expect: 200 });

// ---- a message (the Worker's chatOverPeers setting decides: 410 when the chat travels over the peers) ----
const messageId = randomHex(16);
const text = b64(randomHex(40));
const messageSig = await composite(A, lines('azmeet/v2/msg', room, messageId, keyId, await sha256Hex(text)));
const posted = await call('A posts a message', 'POST', `/rooms/${room}/messages`, { device: A, body: { id: messageId, key_id: keyId, body: text, sig: messageSig }, expect: [201, 410] });
if (posted.status === 201) {
  await call('A posts it again', 'POST', `/rooms/${room}/messages`, { device: A, body: { id: messageId, key_id: keyId, body: text, sig: messageSig }, expect: 200 });
  await call('a message of an unknown key', 'POST', `/rooms/${room}/messages`, { device: A, body: { id: randomHex(16), key_id: randomHex(16), body: text, sig: await composite(A, lines('azmeet/v2/msg', room, messageId, keyId, await sha256Hex(text))) }, expect: [401, 409] });
  await call('the messages', 'GET', `/rooms/${room}/messages?after=0`, { expect: 200 });
}

// ---- the sync ----
await call('the sync', 'GET', `/rooms/${room}/sync?for=${B.id}&after=0&keys_after=0`, { expect: 200 });

// ---- the leaves ----
await call('A takes the endpoint off', 'DELETE', `/rooms/${room}/peers/${node}`, { device: A, expect: 200 });
await call('A takes it off again', 'DELETE', `/rooms/${room}/peers/${node}`, { device: A, expect: 200 });
await call('A leaves', 'DELETE', `/rooms/${room}/members/${A.id}`, { device: A, expect: 200 });
await call('A leaves again', 'DELETE', `/rooms/${room}/members/${A.id}`, { device: A, expect: 200 });
await call('the members after A left', 'GET', `/rooms/${room}/members`, { expect: 200 });

console.log(transcript.join('\n'));
console.error(wrong === 0 ? `contract: every answer as expected (${base})` : `contract: ${wrong} answer(s) not as expected (${base})`);
process.exit(wrong === 0 ? 0 : 1);
