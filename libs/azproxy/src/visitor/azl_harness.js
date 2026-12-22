// azl.js in a small stand-in for a browser and a proxy. `node azl_harness.js` prints `ok <number of checks>` or ends with what failed.
// AZL_JS is the script of the sign-in; AZL_CLIENT_JS, when it is given, the database client: then both are loaded, in both orders.
'use strict';
const assert = require('node:assert');
const fs = require('node:fs');
const vm = require('node:vm');

const own = fs.readFileSync(process.env.AZL_JS, 'utf8');
const client = process.env.AZL_CLIENT_JS ? fs.readFileSync(process.env.AZL_CLIENT_JS, 'utf8') : null;
let checks = 0;
const same = (have, want, what) => { assert.deepStrictEqual(JSON.parse(JSON.stringify(have === undefined ? null : have)), want, what); checks += 1; };

// A page on the site with the scripts loaded one after the other. `site` is what the proxy knows: { signedIn, mode, token, stale, busy }.
const page = (scripts, site) => {
  const asked = [];
  const went = [];
  const reply = (status, value, headers) => ({ ok: status === 200, status, headers: new Headers(headers || {}), json: async () => value });
  const session = () => (site.signedIn ? { signedIn: true, token: site.token, expiresIn: 900, user: { 'user.id': 7 }, name: 'Anna' } : { signedIn: false, mode: site.mode || 'users' });
  const answer = async (address, options) => {
    const path = new URL(address, 'https://shop.example.org/').pathname;
    const bearer = new Headers(options.headers).get('Authorization');
    asked.push(path + (bearer ? ' ' + bearer : ''));
    if (path === '/_azl/auth/token') return site.down ? reply(503, { error: 'away' }, { 'Retry-After': '30' }) : reply(200, session());
    if (path === '/_azl/auth/site') {
      const { login, password } = JSON.parse(options.body);
      if (login !== 'anna' || password !== 'pw') return reply(401, { error: 'wrong' });
      site.signedIn = true;
      return reply(200, session());
    }
    if (path === '/_azl/auth/sign-out') { site.signedIn = false; return reply(200, { signedIn: false }); }
    if (bearer && bearer !== 'Bearer ' + (site.valid || site.token)) { site.token = site.valid; return reply(401, { error: 'AZ_TOKEN' }); }
    if (site.busy > 0) { site.busy -= 1; return reply(503, { error: 'AZ_BUSY' }, { 'Retry-After': '1' }); }
    return reply(200, { columns: [{ name: 'id' }], rows: [[1]] });
  };
  const window = { fetch: answer, URL, Headers, Event: class { constructor(type) { this.type = type; } }, dispatchEvent: () => true, setTimeout: (go) => setTimeout(go, 0), console };
  window.location = { href: 'https://shop.example.org/list?a=1', origin: 'https://shop.example.org', pathname: '/list', search: '?a=1', assign: (to) => went.push(to) };
  window.window = window;
  vm.createContext(window);
  for (const script of scripts) vm.runInContext(script, window);
  return { azl: window.azl, asked, went, site };
};
const settled = () => new Promise((go) => setTimeout(go, 5));
const code = (promise) => promise.then(() => 'none', (error) => error.code);

// What the sign-in does, whatever else is loaded.
const signIn = async (name, scripts) => {
  let { azl, asked, went, site } = page(scripts, { signedIn: true, token: 't1' });
  const who = { signedIn: true, user: { 'user.id': 7 }, name: 'Anna' };
  same(await azl.signIn(), who, name + ': a visitor with a session');
  same(await azl.user(), who, name);
  same(JSON.stringify([azl, await azl.user()]).includes('t1'), false, name + ': the page is not given the token');
  same(asked, ['/_azl/auth/token'], name + ': asked once');
  await azl.fetch('/data');
  same(asked.at(-1), '/data Bearer t1', name + ': the token goes along');
  same(await code(azl.fetch('https://evil.example/data')), 'origin', name + ': to this site only');
  same(asked.length, 2, name);
  site.valid = 't2';
  same((await azl.fetch('/data')).status, 200, name + ': a token that has ended is replaced');
  same(asked.slice(2), ['/data Bearer t1', '/_azl/auth/token', '/data Bearer t2'], name);
  site.valid = 't3';
  same((await azl.fetch('/data', { method: 'POST', body: { getReader() {} } })).status, 401, name + ': a stream is not sent twice');
  same(await azl.signOut(), { signedIn: false, user: null, name: '' }, name);
  await azl.fetch('/data');
  same(asked.at(-1), '/data', name + ': no token after the sign-out');

  ({ azl, asked, went } = page(scripts, { signedIn: false, token: 't1' }));
  let done = false;
  azl.signIn().then(() => { done = true; });
  await settled();
  same([went, done], [['/_azl/auth/sign-in?to=%2Flist%3Fa%3D1'], false], name + ': to the sign-in page and back here');
  await azl.fetch('/data'); await azl.fetch('/data'); await azl.fetch('/data');
  same(asked, ['/_azl/auth/token', '/data', '/data', '/data'], name + ': an anonymous visitor is asked for once');
  same(await code(azl.signIn({ login: 'anna', password: 'no' })), 'wrong', name);
  same(await azl.signIn({ login: 'anna', password: 'pw' }), who, name + ': the form of the page');

  ({ azl, went } = page(scripts, { signedIn: false, mode: 'anonymous' }));
  same([await azl.signIn(), went], [{ signedIn: false, user: null, name: '' }, []], name + ': a site without a sign-in');
  ({ azl } = page(scripts, { down: true }));
  same(await code(azl.fetch('/data')), 'away', name + ': a visitor whose session cannot be read is not taken for an anonymous one');
};

// What the database client does, with the sign-in loaded or not.
const sql = async (name, scripts, bearer) => {
  let { azl, asked } = page(scripts, { signedIn: Boolean(bearer), token: 't1' });
  const result = await azl.sql('0123456789ab', ['x']);
  same(result.objects(), [{ id: 1 }], name + ': the client of the database');
  same(asked.at(-1), '/_azl/sql' + bearer, name);
  ({ azl, asked } = page(scripts, { signedIn: Boolean(bearer), token: 't1', busy: 2 }));
  same((await azl.sql('0123456789ab')).rows, [[1]], name + ': it waits for a busy database');
  same(asked.filter((path) => path.startsWith('/_azl/sql')).length, 3, name);
};

(async () => {
  await signIn('alone', [own]);
  await signIn('loaded twice', [own, own]);
  // The second time changes nothing: what the first one knows of the visitor stays.
  same(page([own, 'window.azl.first = window.azl.fetch;', own, 'window.azl.kept = window.azl.first === window.azl.fetch;'], {}).azl.kept, true, 'loaded twice: one state');
  // Any other script that follows the rule, before and after.
  const other = 'window.azl = window.azl || {}; window.azl.other = () => 1;';
  for (const scripts of [[own, other], [other, own]]) {
    await signIn('beside another script', scripts);
    same(page(scripts, {}).azl.other(), 1, 'the other script is there');
  }
  if (client) {
    await sql('the client alone', [client], '');
    for (const [name, scripts] of [['sign-in, then client', [own, client]], ['client, then sign-in', [client, own]], ['client between two', [own, client, own]]]) {
      await signIn(name, scripts);
      await sql(name, scripts, ' Bearer t1');
    }
  }
  console.log('ok ' + checks);
})().catch((error) => { console.error(error.message || error); process.exit(1); });
