#!/usr/bin/env node
// bridge_conformance.mjs -- SANDBOX COMMAND...: the sandbox's card fields page and the pay site's
// Stripe page (fields-stripe-v1.js) tell the app the same things for a paid card, a card with a
// 3-D Secure step and a declined card: the sequences in bridge_conformance.json. Both pages run in
// Node's vm with a small stand-in document. The sandbox's page talks to the sandbox itself (the
// command after `--`, given `--port 0 --webhook-url ...`); Stripe's page gets a stand-in Stripe.js
// that answers as Stripe.js does for those cards. Nothing leaves this computer, no packages.
// One PASS / FAIL line per page and payment; the exit code is the number of failures.

import { spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';

const here = dirname(fileURLToPath(import.meta.url));
const expected = JSON.parse(readFileSync(join(here, 'bridge_conformance.json'), 'utf8'));
const SCENARIOS = ['success', 'three_d_secure', 'decline'];
const CARDS = { success: '4242424242424242', three_d_secure: '4000002500003155', decline: '4000000000000002' };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (what, fn, ms = 10000) => {
  const end = Date.now() + ms;
  for (;;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await sleep(25);
  }
};

// ---- what the app reads (azul-pay's parse_bridge, in short) ----
const ARGS = { ready: [], height: ['v'], brand: ['v'], complete: ['v'], last4: ['v'], error: ['code', 'message'], result: ['v', 'code'] };
const wellFormed = (u) => {
  if (!u.startsWith('/_bridge/')) return `not a bridge message: ${u}`;
  const [path, query = ''] = u.split('?');
  const allowed = ARGS[path.slice('/_bridge/'.length)];
  if (!allowed) return `an unknown message: ${u}`;
  if (query.length > 512) return `too long: ${u}`;
  const keys = [...new URLSearchParams(query).keys()];
  if (new Set(keys).size !== keys.length || keys.some((k) => !allowed.includes(k))) return `bad arguments: ${u}`;
  const p = new URLSearchParams(query);
  for (const k of ['code']) if (p.has(k) && !/^[a-z0-9_]{1,64}$/.test(p.get(k))) return `a bad code: ${u}`;
  if (p.has('message') && (p.get('message').length > 200 || /[\u0000-\u001f\u007f-\u009f]/.test(p.get('message')))) return `a bad message: ${u}`;
  return '';
};
// the decisive messages: ready, the last completeness before Pay, error codes, the final result
const decisive = (log) => {
  const out = [];
  let complete = null;
  for (const u of log) {
    if (u === '#confirm') {
      if (complete !== null) out.push(`/_bridge/complete?v=${complete}`);
      continue;
    }
    const [path, query = ''] = u.split('?');
    const name = path.slice('/_bridge/'.length);
    const p = new URLSearchParams(query);
    if (name === 'ready') out.push('/_bridge/ready');
    else if (name === 'complete') complete = p.get('v');
    else if (name === 'error') out.push(`/_bridge/error?code=${p.get('code')}`);
    else if (name === 'result' && p.get('v') !== 'requires_action') {
      out.push(`/_bridge/result?v=${p.get('v')}${p.get('code') ? `&code=${p.get('code')}` : ''}`);
    }
  }
  return out;
};
const terminal = (log) => log.some((u) => u.startsWith('/_bridge/result?') && !u.includes('v=requires_action'));

// ---- a page in a vm: the document stand-in, its navigations logged ----
const element = (extra = {}) => Object.assign({ hidden: false, textContent: '', value: '', dataset: {}, style: {}, addEventListener() {} }, extra);
const page = (source, hash, globals, ids) => {
  const log = [];
  const listeners = [];
  let current = `#${hash}`;
  const location = {
    get hash() { return current; },
    set href(u) { log.push(String(u)); },
    get href() { return ''; },
  };
  const document = { getElementById: (id) => ids[id] || null, body: element({ scrollHeight: 240 }) };
  const ctx = { location, document, setTimeout, clearTimeout, URLSearchParams, console, ...globals };
  ctx.window = ctx;
  ctx.addEventListener = (ev, fn) => { if (ev === 'hashchange') listeners.push(fn); };
  vm.createContext(ctx);
  vm.runInContext(source, ctx);
  return {
    log,
    command(cmd) {
      if (cmd.includes('cmd=confirm')) log.push('#confirm');
      current = `#${hash}&${cmd}`;
      for (const fn of listeners) fn({});
    },
  };
};

const failures = [];
const check = async (name, scenario, run) => {
  try {
    const log = await run();
    const problems = log.filter((u) => u !== '#confirm').map(wellFormed).filter(Boolean);
    if (problems.length) throw new Error(problems.join('; '));
    const got = decisive(log);
    if (JSON.stringify(got) !== JSON.stringify(expected[scenario])) throw new Error(`sent ${got.join(', ')}`);
    if (scenario === 'three_d_secure') {
      const last = log.findLastIndex((u) => u.startsWith('/_bridge/result?'));
      if (!log.slice(0, last).some((u) => u.startsWith('/_bridge/height?'))) throw new Error('no room asked for the bank step');
    }
    console.log(`PASS ${name} ${scenario}`);
  } catch (e) {
    failures.push(name);
    console.log(`FAIL ${name} ${scenario}: ${e && e.message || e}`);
  }
};

// ---- Stripe's page against a stand-in Stripe.js ----
const stripeSource = readFileSync(join(here, 'fields-stripe-v1.js'), 'utf8');
// Stripe.js for one payment: Checkout elements (initCheckoutElementsSdk, loadActions, confirm)
const fakeStripe = (scenario, seen) => function Stripe(pk) {
  seen.pk = pk;
  return {
    initCheckoutElementsSdk(o) {
      seen.clientSecret = o.clientSecret;
      const handlers = {};
      let totalRead = false;
      const session = (canConfirm) => ({ canConfirm, get total() { totalRead = true; return { total: { amount: '59,99 EUR' } }; } });
      seen.type = () => handlers.change && handlers.change(session(true));
      return {
        on(ev, fn) { handlers[ev] = fn; },
        changeAppearance() {},
        createPaymentElement() {
          const on = {};
          return {
            on(ev, fn) { on[ev] = fn; },
            mount(at) {
              seen.mounted = at;
              setTimeout(() => { if (on.ready) on.ready({}); if (handlers.change) handlers.change(session(false)); }, 10);
            },
            clear() {},
          };
        },
        loadActions: async () => ({
          type: 'success',
          actions: {
            async confirm(options) {
              // Stripe.js refuses a confirm whose page never read the total
              if (!totalRead) return { type: 'error', error: { type: 'integration_error', code: 'total_not_read', message: 'Read the total first.' } };
              if (scenario === 'decline') return { type: 'error', error: { type: 'card_error', code: 'card_declined', message: 'Your card was declined.' } };
              // the bank's step shows in Stripe's own frame; confirm answers after it
              if (scenario === 'three_d_secure') await sleep(200);
              // without redirect: 'if_required' Stripe.js leaves the page for the return URL
              if (!options || options.redirect !== 'if_required') { seen.left = true; return new Promise(() => {}); }
              return { type: 'success', session: session(true) };
            },
          },
        }),
      };
    },
  };
};
for (const scenario of SCENARIOS) {
  await check('stripe', scenario, async () => {
    const seen = {};
    const ids = { fields: element({ dataset: { account: 'pk_test_placeholder' } }), total: element() };
    // a link that names an account of its own changes nothing
    const p = page(stripeSource, 'pk=pk_test_somebody_else&cs=cs_test_placeholder_secret_x&locale=en&look=flora-light', { Stripe: fakeStripe(scenario, seen) }, ids);
    await until('ready', () => p.log.includes('/_bridge/ready'));
    if (seen.mounted !== '#fields' || seen.pk !== 'pk_test_placeholder' || seen.clientSecret !== 'cs_test_placeholder_secret_x') {
      throw new Error(`mounted ${seen.mounted} with ${seen.pk} / ${seen.clientSecret}`);
    }
    seen.type();
    await until('complete', () => p.log.includes('/_bridge/complete?v=1'));
    p.command('cmd=confirm&name=Test+Payer&n=1');
    await until('the result', () => terminal(p.log) || seen.left);
    if (seen.left) throw new Error('confirm left the page for the return URL');
    await sleep(400);
    return p.log;
  });
}

// ---- the sandbox's page against the sandbox ----
const dashes = process.argv.indexOf('--');
if (dashes < 0 || !process.argv[dashes + 1]) {
  console.log('FAIL sandbox: no sandbox command (-- COMMAND...)');
  process.exit(failures.length + 1);
}
const receiver = createServer((req, res) => { req.resume(); req.on('end', () => { res.writeHead(200); res.end('{}'); }); });
await new Promise((r) => receiver.listen(0, '127.0.0.1', r));
const APP = `http://127.0.0.1:${receiver.address().port}`;
const cmd = process.argv.slice(dashes + 1);
const sandbox = spawn(cmd[0], [...cmd.slice(1), '--port', '0', '--webhook-url', `${APP}/hooks/{provider}`], { stdio: ['ignore', 'pipe', 'inherit'] });
let BASE = '';
sandbox.stdout.on('data', (d) => { const m = String(d).match(/on (http:\/\/127\.0\.0\.1:\d+)/); if (m && !BASE) BASE = m[1]; });
try {
  await until('the sandbox to start', () => BASE, 15000);
  const STRIPE = (await (await fetch(`${BASE}/_dev/keys`)).json()).providers['fake-stripe'];
  const html = await (await fetch(STRIPE.fields_page)).text();
  const source = [...html.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g)].map((m) => m[1]).find((s) => s.includes('/_bridge/'));
  if (!source) throw new Error('no bridge script on the sandbox fields page');
  const origin = new URL(STRIPE.fields_page).origin;
  let made = 0;
  const session = async () => {
    const ref = `conformance-${++made}`;
    const body = new URLSearchParams({
      mode: 'payment', ui_mode: 'elements', client_reference_id: ref, 'metadata[provider_ref]': ref,
      'line_items[0][quantity]': '1', 'line_items[0][price_data][currency]': 'eur',
      'line_items[0][price_data][unit_amount]': '5999', 'line_items[0][price_data][product_data][name]': 'Test product',
      'payment_method_types[0]': 'card', 'payment_intent_data[metadata][provider_ref]': ref,
      expires_at: String(Math.floor(Date.now() / 1000) + 3600), return_url: `${APP}/return/ok`,
    });
    const r = await fetch(`${STRIPE.api}/v1/checkout/sessions`, {
      method: 'POST',
      headers: { authorization: `Bearer ${STRIPE.secret_key}`, 'content-type': 'application/x-www-form-urlencoded', 'idempotency-key': ref },
      body,
    });
    if (r.status !== 200) throw new Error(`session: ${r.status} ${await r.text()}`);
    return r.json();
  };
  for (const scenario of SCENARIOS) {
    await check('sandbox', scenario, async () => {
      const s = await session();
      const field = () => element();
      const F = element({ card_number: field(), exp: field(), cvc: field(), iban: field(), country: element({ value: 'DE' }),
        reset() { for (const k of ['card_number', 'exp', 'cvc', 'iban']) this[k].value = ''; } });
      const ids = { f: F, err: element(), sca: element({ hidden: true }), card: element(), sepa: element({ hidden: true }) };
      const local = (u, o) => fetch(new URL(u, origin), o);
      const hash = `pk=${encodeURIComponent(STRIPE.publishable_key)}&cs=${encodeURIComponent(s.client_secret)}&locale=en&look=flora-light`;
      const p = page(source, hash, { fetch: local }, ids);
      await until('ready', () => p.log.includes('/_bridge/ready'));
      F.card_number.value = CARDS[scenario];
      F.exp.value = '1234';
      F.cvc.value = '123';
      F.oninput();
      await until('complete', () => p.log.includes('/_bridge/complete?v=1'));
      p.command('cmd=confirm&name=Test+Payer&n=1');
      if (scenario === 'three_d_secure') {
        await until('the bank step', () => !ids.sca.hidden);
        ids.sca.onclick({ target: { value: 'complete' } });
      }
      await until('the result', () => terminal(p.log));
      await sleep(400);
      return p.log;
    });
  }
} catch (e) {
  failures.push('sandbox');
  console.log(`FAIL sandbox: ${e && e.message || e}`);
} finally {
  sandbox.kill();
  receiver.close();
}
process.exit(failures.length);
