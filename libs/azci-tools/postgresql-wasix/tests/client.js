// client.js HOST PORT USER PASSWORD DATABASE: a PostgreSQL client of Node's own modules alone, for the network between two guests: password (SCRAM), a table,
// an insert, a query, an error. Prints the same lines as client.py.
const net = require('net'), crypto = require('crypto');
const [host, port, user, password, database] = process.argv.slice(2);
const s = net.connect(Number(port), host);
let kept = Buffer.alloc(0), wanted = null, over = false;
const fail = (why) => { console.log(why); process.exit(1); };
s.on('data', (part) => { kept = Buffer.concat([kept, part]); look(); });
s.on('error', (e) => fail('error: ' + e.code));
s.on('close', () => { if (!over) fail('the server hung up'); });
function look() {
  if (!wanted || kept.length < 5 || kept.length < 1 + kept.readInt32BE(1)) return;
  const end = 1 + kept.readInt32BE(1), m = [String.fromCharCode(kept[0]), kept.subarray(5, end)], told = wanted;
  kept = kept.subarray(end); wanted = null; told(m);
}
const message = () => new Promise((told) => { wanted = told; look(); });
const int = (n) => { const b = Buffer.alloc(4); b.writeInt32BE(n); return b; };
const send = (kind, body) => s.write(Buffer.concat([Buffer.from(kind), int(body.length + 4), body]));
const code = (body) => body.toString().split('\0').find((part) => part[0] === 'C').slice(1);
const sign = (key, text) => crypto.createHmac('sha256', key).update(text).digest();
async function scram(body) { // RFC 7677
  if (!body.includes('SCRAM-SHA-256\0')) fail('the server wants another method');
  const first = 'n=,r=' + crypto.randomBytes(18).toString('base64');
  send('p', Buffer.concat([Buffer.from('SCRAM-SHA-256\0'), int(first.length + 3), Buffer.from('n,,' + first)]));
  const told = (await message())[1].subarray(4).toString(), f = Object.fromEntries(told.split(',').map((p) => [p[0], p.slice(2)]));
  const salted = crypto.pbkdf2Sync(password, Buffer.from(f.s, 'base64'), Number(f.i), 32, 'sha256'), last = 'c=biws,r=' + f.r, all = `${first},${told},${last}`;
  const key = sign(salted, 'Client Key'), mask = sign(crypto.createHash('sha256').update(key).digest(), all);
  send('p', Buffer.from(last + ',p=' + Buffer.from(key.map((b, i) => b ^ mask[i])).toString('base64')));
  if ((await message())[1].subarray(4).toString() !== 'v=' + sign(sign(salted, 'Server Key'), all).toString('base64')) fail('the server does not know the password');
}
async function query(text) {
  send('Q', Buffer.from(text + '\0'));
  const rows = []; let done, failed;
  for (;;) {
    const [kind, body] = await message();
    if (kind === 'D') { let at = 2; const row = []; for (let k = body.readInt16BE(0); k > 0; k--) { const n = body.readInt32BE(at); row.push(n < 0 ? null : body.subarray(at + 4, at + 4 + n).toString()); at += 4 + Math.max(n, 0); } rows.push(row); }
    if (kind === 'C') done = body.subarray(0, -1).toString();
    if (kind === 'E') failed = code(body);
    if (kind === 'Z') return [failed || done, rows];
  }
}
const show = ([done, rows]) => console.log(done, rows.length ? '[' + rows.map((r) => '[' + r.map((v) => `'${v}'`).join(', ') + ']').join(', ') + ']' : '[]');
(async () => {
  const words = Buffer.concat([int(196608), Buffer.from(`user\0${user}\0database\0${database}\0\0`)]);
  s.write(Buffer.concat([int(words.length + 4), words]));
  for (;;) {
    const [kind, body] = await message();
    if (kind === 'E') fail('refused: ' + code(body));
    if (kind === 'R' && body.readInt32BE(0) === 10) { await scram(body.subarray(4)); console.log('password: ok'); }
    if (kind === 'Z') break;
  }
  show(await query('create temp table t(i integer primary key, s text)'));
  show(await query("insert into t select g, 'row ' || g from generate_series(1, 1000) g"));
  show(await query('select count(*), sum(i), max(s) from t'));
  const big = await query("select repeat('x', 1000000)"); console.log(big[0], big[1][0][0].length);
  show(await query("insert into t values (1, 'again')"));
  show(await query("select 'still here'"));
  over = true; s.end();
})();
