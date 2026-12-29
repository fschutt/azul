// The key of an app's debug server, for the Node scripts that start one and talk to it (scripts/debug_key.py says why there is one).
//
//     spawn(APP, [], { env: { ...process.env, AZ_BACKEND: 'headless', ...env(PORT) } });
//     await ask(PORT, '/', { method: 'POST', body: JSON.stringify({ op: 'get_state' }) });

import { randomBytes } from 'node:crypto';

const VARIABLE = 'AZ_DEBUG_KEY';
let made = null;

/** The key of this run: the one in the environment, else one made now and kept. */
function key() {
  const given = process.env[VARIABLE];
  if (given !== undefined) {
    if (!/^[0-9a-f]{32}$/.test(given)) throw new Error(`${VARIABLE} is no key: it has 32 digits, 0-9 and a-f`);
    return given;
  }
  made ??= randomBytes(16).toString('hex');
  return made;
}

/** The two variables that start the debug server of an app on `port` with the key of this run. */
export function env(port) {
  return { AZ_DEBUG: String(port), [VARIABLE]: key() };
}

/** `fetch` of `path` on the debug server at `port` of this computer, with the key. The server never sends to another address: a
 *  redirect is an error. */
export function ask(port, path, init = {}) {
  return fetch(`http://127.0.0.1:${Number(port)}${path}`, { ...init, redirect: 'error', headers: { ...init.headers, 'X-Azul-Key': key() } });
}

/** Lets the page of `cdp` (a tab of a Chrome that this run started) in to the debug server at `port`: the cookie that a one-time
 *  link would give it. */
export async function letIn(cdp, port) {
  const answer = await cdp.send('Network.setCookie', {
    name: `azul_key_${port}`, value: key(), url: `http://127.0.0.1:${port}/`, path: '/', httpOnly: true, sameSite: 'Strict',
  });
  if (answer.success === false) throw new Error('the browser did not take the key of the debug server');
}
