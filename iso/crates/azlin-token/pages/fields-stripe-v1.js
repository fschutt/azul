// The card fields of the app's payment popover: Stripe's Payment Element on a Checkout Session
// (ui_mode elements). The session, the language and the look come in the fragment (cs, locale, look), never to a server.
// Whom the card pays does NOT come from there: the server wrote its own Stripe account into the page. Anybody can make a
// link to this page, and one that could name an account would send the money to whoever made it. A session of another
// account does not open under this one.
// The page tells the app things by navigating to /_bridge/<message> (the app cancels those, so the
// page stays) and hears the app through new fragments (cmd=confirm|reset|look, with n=<seq>).
(function () {
  'use strict';
  var q = new URLSearchParams(location.hash.slice(1));
  var queue = [], busy = false, seen = '', complete = '', confirming = false, actions = null;
  // one navigation at a time: a second one in the same task would replace the first
  function go() {
    if (busy || !queue.length) return;
    busy = true;
    location.href = queue.shift();
    setTimeout(function () { busy = false; go(); }, 150);
  }
  function bridge(msg, args) {
    var s = new URLSearchParams(args || {}).toString();
    queue.push('/_bridge/' + msg + (s ? '?' + s : ''));
    go();
  }
  // the app takes a code of [a-z0-9_]{1,64} and a message of at most 200 plain characters
  function code(c) {
    var t = String(c || '').toLowerCase().replace(/[^a-z0-9_]/g, '_').slice(0, 64);
    return t || 'failed';
  }
  function text(m) {
    return String(m || '').replace(/[\u0000-\u001f\u007f-\u009f]/g, ' ').trim().slice(0, 200);
  }
  function failed(e) {
    var c = code(e && e.code), m = text(e && e.message);
    bridge('error', m ? { code: c, message: m } : { code: c });
    bridge('result', { v: 'failed', code: c });
  }
  function height(px) {
    bridge('height', { v: String(Math.max(1, Math.min(4000, Math.ceil(px)))) });
  }
  function appearance(look) {
    return { theme: /dark/.test(look || '') ? 'night' : 'stripe' };
  }

  var stripe = Stripe(document.getElementById('fields').dataset.account, { locale: q.get('locale') || 'auto' });
  var checkout = stripe.initCheckoutElementsSdk({
    clientSecret: q.get('cs') || '',
    elementsOptions: { appearance: appearance(q.get('look')) }
  });
  checkout.on('change', function (session) {
    // Stripe.js confirms only for a page that read the total; the popover shows the price itself
    var total = document.getElementById('total');
    if (total && session && session.total && session.total.total) total.textContent = session.total.total.amount;
    var now = session && session.canConfirm ? '1' : '0';
    if (now !== complete) { complete = now; bridge('complete', { v: now }); }
  });
  var element = checkout.createPaymentElement();
  element.on('ready', function () { bridge('ready'); });
  element.mount('#fields');
  checkout.loadActions().then(function (r) {
    if (r && r.type === 'success') actions = r.actions; else failed(r && r.error);
  }, failed);
  // the slot follows the fields' height, but not while a bank's step needs the room
  if (typeof ResizeObserver === 'function') {
    var fields = document.getElementById('fields');
    new ResizeObserver(function () { if (!confirming) height(fields.offsetHeight); }).observe(fields);
  }

  window.addEventListener('hashchange', function () {
    var c = new URLSearchParams(location.hash.slice(1)), cmd = c.get('cmd'), n = c.get('n') || '';
    if (n && n === seen) return;
    seen = n;
    if (cmd === 'reset') { if (element.clear) element.clear(); return; }
    if (cmd === 'look') { if (checkout.changeAppearance) checkout.changeAppearance(appearance(c.get('look'))); return; }
    if (cmd !== 'confirm' || confirming) return;
    if (!actions) { failed({ code: 'not_ready', message: 'The card fields are still loading.' }); return; }
    // the cardholder name stays on the app's card artwork: Stripe's card payments need none, and a
    // billing address handed to confirm wants a country with it
    confirming = true;
    // 3-D Secure opens over the fields inside Stripe's frame: room for it until the answer
    height(600);
    actions.confirm({ redirect: 'if_required' }).then(function (r) {
      confirming = false;
      height(document.body.scrollHeight);
      if (r && r.type === 'success') bridge('result', { v: 'succeeded' }); else failed(r && r.error);
    }, function (e) {
      confirming = false;
      failed(e);
    });
  });
})();
