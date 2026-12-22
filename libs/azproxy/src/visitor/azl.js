// Sign-in for a page behind Page Proxy: <script src="/_azl/azl.js"></script>, then azl.signIn(). The page never handles a password or a
// token: the session is in a cookie that no script reads, and this file keeps the token to itself.
//
// window.azl is one plain object for every script of the proxy, in any order: each takes the one that is there, or makes it, and adds its own
// names. This file adds user, signIn, signOut, account and fetch. The database client (/_azl/client.js) adds sql and sends it with azl.fetch.
(() => {
  'use strict';
  const azl = window.azl = window.azl || {};
  if (azl.signIn) return;
  // The visitor who is signed in, or null; until when that is taken as true without asking.
  let held = null;
  let until = 0;
  let asking = null;
  const post = (path, body) => window.fetch('/_azl/auth/' + path, { method: 'POST', credentials: 'same-origin', cache: 'no-store', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body || {}) });
  const failed = (code, reply) => {
    const error = new Error(code);
    error.code = code;
    if (reply) error.status = reply.status;
    const wait = reply && Number(reply.headers.get('Retry-After'));
    if (wait) error.retryAfter = wait;
    return error;
  };
  const read = async (reply) => {
    const answer = await reply.json().catch(() => ({}));
    if (!reply.ok) throw failed(answer.error || 'away', reply);
    return answer;
  };
  const take = (answer) => {
    const signedIn = Boolean(answer.signedIn && answer.token);
    held = signedIn ? { token: answer.token, user: answer.user, name: answer.name } : null;
    // That nobody is signed in is believed for a minute, so a page of an anonymous visitor does not ask before each request.
    until = Date.now() + (signedIn ? answer.expiresIn - 30 : 60) * 1000;
    return answer;
  };
  const ask = () => {
    asking = asking || post('token').then(read).then(take).finally(() => { asking = null; });
    return asking;
  };
  const fresh = async () => { if (Date.now() >= until) await ask(); return held; };
  const shown = () => (held ? { signedIn: true, user: { ...held.user }, name: held.name || '' } : { signedIn: false, user: null, name: '' });

  Object.assign(azl, {
    // Who the visitor is, without asking for a sign-in.
    async user() { if (!held || Date.now() >= until) await ask(); return shown(); },

    // Resolves with the visitor. One who has not signed in is sent to the sign-in page of the site and comes back to this address; with
    // { login, password } (a site with its own users and its own form) there is no other page.
    async signIn(options) {
      if (options && options.login !== undefined) {
        take(await read(await post('site', { login: options.login, password: options.password })));
        return shown();
      }
      const answer = held && Date.now() < until ? null : await ask();
      if (held || (answer && answer.mode === 'anonymous')) return shown();
      const to = (options && options.to) || location.pathname + location.search;
      location.assign('/_azl/auth/sign-in?to=' + encodeURIComponent(to));
      return new Promise(() => {});
    },

    async signOut(options) {
      await read(await post('sign-out', { everywhere: Boolean(options && options.everywhere) }));
      take({ signedIn: false });
      return shown();
    },

    // The page with the devices of the visitor.
    account() { location.assign('/_azl/auth/account'); },

    // fetch() to this site with the token of the visitor. A token that has just ended is replaced once.
    async fetch(path, init) {
      const url = new URL(path, location.href);
      if (url.origin !== location.origin) throw failed('origin');
      const send = async () => {
        const headers = new Headers((init && init.headers) || {});
        const who = await fresh();
        if (who) headers.set('Authorization', 'Bearer ' + who.token);
        return { who, reply: await window.fetch(url, { ...init, headers }) };
      };
      const { who, reply } = await send();
      // A body that is a stream has been read and cannot be sent again.
      const once = init && init.body && typeof init.body.getReader === 'function';
      if (reply.status !== 401 || !who || once) return reply;
      if (held === who) until = 0;
      return (await send()).reply;
    },
  });
})();
