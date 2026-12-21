// What a deploy asks Cloudflare itself: whose account holds the zone, which Worker has an address, which version is live and with
// which bindings. The deploy goes through Wrangler. Going back goes through this file, because Wrangler asks a question when a
// secret changed since, and without a terminal its answer is "no", with the exit code of a success.

import { Stop, wrangler } from "./programs.mjs";
import { readFileSync } from "node:fs";

export const ZONE = "azlin.io";

/**
 * The address of the stand-ins of a test: the loopback only, so that no setting can send a token elsewhere. The programs must be
 * stand-ins as well: with the real Wrangler behind it, a setting that was left over would turn off the checks of a real deploy.
 */
export function testOrigin() {
  const value = process.env.AZLIN_WORKERS_TEST;
  if (!value) return null;
  const programs = process.env.AZLIN_WORKERS_TEST_PROGRAMS;
  if (!programs || process.env.PATH.split(":")[0] !== programs) throw new Stop("AZLIN_WORKERS_TEST is set, and this is not a test. Unset it");
  if (!/^http:\/\/127\.0\.0\.1:\d{1,5}$/.test(value)) throw new Stop("AZLIN_WORKERS_TEST is not an address of this computer");
  return value;
}

function login() {
  const file = process.env.CF_API_TOKEN_FILE;
  if (!process.env.CLOUDFLARE_API_TOKEN && file) process.env.CLOUDFLARE_API_TOKEN = readFileSync(file, "utf8").trim();
  const answer = wrangler(["auth", "token", "--json"]);
  let token = null;
  try {
    const found = JSON.parse(answer.out);
    if (found.type !== "api_key") token = found.token;
  } catch {
    // not logged in: no JSON
  }
  if (!answer.ok || !token) throw new Stop("not logged in to Cloudflare. Run: npx wrangler@4.168.0 login");
  return token;
}

export async function openCloudflare() {
  const base = testOrigin() ? `${testOrigin()}/client/v4` : "https://api.cloudflare.com/client/v4";
  let token = login();

  /** Asks again when nobody answered, or when the answer says "later". A refusal is an answer. */
  async function call(method, path, body, whole = false) {
    for (let n = 1; ; n += 1) {
      try {
        return await once(method, path, body, whole);
      } catch (error) {
        // A login lives for about an hour and may end while this runs: Wrangler takes a new one when it is asked.
        const ended = error.status === 401 || error.status === 403;
        const later = ended || error.status === undefined || error.status === 429 || error.status >= 500;
        if (n >= (ended ? 2 : 4) || !later) throw error;
        if (ended) token = login();
        await new Promise((done) => setTimeout(done, testOrigin() ? 5 : n * 3000));
      }
    }
  }
  async function once(method, path, body, whole) {
    let answer;
    try {
      answer = await fetch(base + path, {
        method,
        headers: { Authorization: `Bearer ${token}`, ...(body ? { "Content-Type": "application/json" } : {}) },
        body: body ? JSON.stringify(body) : undefined,
        redirect: "error",
        signal: AbortSignal.timeout(30_000),
      });
    } catch (error) {
      throw new Stop(`Cloudflare did not answer (${error.cause?.code ?? error.name})`);
    }
    const data = await answer.json().catch(() => null);
    if (answer.ok && data?.success) return whole ? data : data.result;
    const why = (data?.errors ?? []).map((e) => `${e.message} [${e.code}]`).join("; ") || `HTTP ${answer.status}`;
    throw Object.assign(new Stop(`Cloudflare refused ${method} ${path.replace(/accounts\/[0-9a-f]+/, "accounts/...")}: ${why}`), { status: answer.status });
  }
  const orNull = (promise) => promise.catch((e) => (e.status === 404 ? null : Promise.reject(e)));

  // The right account is the one that holds the zone. No setting has to name it, and a wrong one is caught here.
  const zones = await call("GET", `/zones?name=${ZONE}`);
  const zone = zones.find((z) => z.name === ZONE);
  if (!zone) {
    throw new Stop(`wrong account: this login does not see ${ZONE}. Log in to the account that holds it, or give the token the right "Zone: Read" for it`);
  }
  const account = zone.account.id;
  const wanted = process.env.CLOUDFLARE_ACCOUNT_ID;
  if (wanted && wanted !== account) throw new Stop(`wrong account: CLOUDFLARE_ACCOUNT_ID names another account than the one that holds ${ZONE}`);
  if (zone.status !== "active") throw new Stop(`${ZONE} is ${zone.status} at Cloudflare, not active`);

  const script = (name) => `/accounts/${account}/workers/scripts/${name}`;
  return {
    account,
    accountName: zone.account.name,
    nameServers: zone.name_servers ?? [],
    /** Which Worker each custom domain of the zone belongs to. */
    async domains() {
      const found = new Map();
      for (let page = 1; page <= 20; page += 1) {
        const { result, result_info: info } = await call("GET", `/accounts/${account}/workers/domains/records?page=${page}&per_page=50`, null, true);
        const fresh = result.filter((d) => !found.has(d.hostname));
        for (const d of fresh) found.set(d.hostname, d.service);
        if (fresh.length === 0 || (info?.total_pages !== undefined && page >= info.total_pages)) break;
      }
      return found;
    },
    /** The version that gets all requests, or null when the Worker does not exist. */
    async live(name) {
      const deployment = (await orNull(call("GET", `${script(name)}/deployments`)))?.deployments?.[0];
      if (!deployment) return null;
      if (deployment.versions.length !== 1) throw new Stop(`${name} has a deploy in two halves (${deployment.versions.length} versions share the requests). End it first`);
      return deployment.versions[0].version_id;
    },
    bindings: async (name, version) => (await call("GET", `${script(name)}/versions/${version}`)).resources?.bindings ?? [],
    secrets: async (name) => ((await orNull(call("GET", `${script(name)}/secrets`))) ?? []).map((s) => s.name),
    /** Puts `version` in front of all requests, and asks which one is there. */
    async goTo(name, version, why) {
      await call("POST", `${script(name)}/deployments?force=true`, {
        strategy: "percentage",
        versions: [{ version_id: version, percentage: 100 }],
        annotations: { "workers/message": why.slice(0, 100) },
      });
      const now = await this.live(name);
      if (now !== version) throw new Stop(`Cloudflare took the change, but ${now} is live, not ${version}`);
    },
  };
}

/** The bindings of a build: Wrangler writes the whole upload to a file, and its first part is the metadata. */
export function builtBindings(form) {
  const text = form.toString("latin1");
  const at = text.indexOf('name="metadata"');
  const start = text.indexOf("\r\n\r\n", at) + 4;
  const end = text.indexOf("\r\n--", start);
  if (at < 0 || start < 4 || end < 0) throw new Stop("the build has no metadata: the pinned Wrangler writes another form now");
  const { bindings } = JSON.parse(Buffer.from(text.slice(start, end), "latin1").toString("utf8"));
  if (!Array.isArray(bindings)) throw new Stop("the metadata of the build has no bindings");
  return bindings;
}

/**
 * What the new version would lose or change against the live one, before it is live. `needed`: names the build must have.
 * `secrets`: names that the deploy stores. A secret of the live version stays without being named.
 */
export function compareBindings(built, live, { needed = [], secrets = [], drop = [] } = {}) {
  const wrong = [];
  const changes = [];
  const now = new Map(built.map((b) => [b.name, b]));
  for (const name of needed) if (!now.has(name)) wrong.push(`the build has no binding ${name}`);
  for (const before of live) {
    const after = now.get(before.name);
    if (before.type === "secret_text") {
      if (after) wrong.push(`${before.name} is a secret of the live version, and a plain setting in the build`);
    } else if (!after) {
      if (secrets.includes(before.name)) wrong.push(`${before.name} is a plain setting of the live version, and a secret in the new one`);
      else if (drop.includes(before.name)) changes.push(`${before.name}: dropped`);
      else wrong.push(`the live version has ${before.name} (${before.type}), the build has not`);
    } else if (after.type !== before.type) wrong.push(`${before.name} is ${before.type} in the live version and ${after.type} in the build`);
    else if (before.type === "plain_text" && before.text !== after.text && before.name !== "RELEASE") changes.push(`${before.name}: ${before.text} -> ${after.text}`);
    else if (before.type === "r2_bucket" && before.bucket_name !== after.bucket_name) wrong.push(`${before.name} names the bucket ${after.bucket_name}, the live version ${before.bucket_name}`);
  }
  return { wrong, changes };
}
