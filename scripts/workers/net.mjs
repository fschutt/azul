// Requests to the live Worker. A new name takes minutes to reach every resolver, and one that asked too early remembers "there is
// no such name" for longer still. So the names are looked up at the name servers of the zone themselves.

import { Resolver } from "node:dns/promises";
import http from "node:http";
import https from "node:https";
import { testOrigin } from "./cloudflare.mjs";
import { Stop } from "./programs.mjs";

const MAX_BODY = 512 * 1024 * 1024;

/** Asks the name servers of the zone. Null for a name or a record that is not there. */
export async function openDns(nameServers) {
  if (testOrigin()) {
    const ask = async (type, name) => {
      const answer = await fetch(`${testOrigin()}/dns/${type}/${name}`);
      if (!answer.ok) throw new Stop("the name servers of the zone did not answer (test)");
      return answer.json();
    };
    return { address: (name) => ask("A", name), exists: async (name) => (await ask("A", name)) !== null, txt: (name) => ask("TXT", name) };
  }
  const system = new Resolver({ timeout: 5000, tries: 2 });
  const addresses = (await Promise.all(nameServers.map((n) => system.resolve4(n).catch(() => [])))).flat();
  if (addresses.length === 0) throw new Stop("the name servers of the zone cannot be found. Is this computer online?");
  const zone = new Resolver({ timeout: 5000, tries: 2 });
  zone.setServers(addresses);
  const orNull = (promise) => promise.catch((e) => (e.code === "ENOTFOUND" || e.code === "ENODATA" ? null : Promise.reject(new Stop(`the name servers of the zone did not answer (${e.code})`))));
  return {
    address: async (name) => (await orNull(zone.resolve4(name)))?.[0] ?? null,
    exists: async (name) => (await Promise.all(["A", "AAAA", "CNAME"].map((t) => orNull(zone.resolve(name, t))))).some((r) => r !== null),
    txt: async (name) => (await orNull(zone.resolveTxt(name)))?.map((parts) => parts.join("")) ?? null,
  };
}

/**
 * A client for one base address (`https://meet.azlin.io`, or `http://127.0.0.1:8790` for the local run). Redirects are answers, not
 * followed. `headers` go with every request.
 */
export function openClient(base, { dns = null, headers = {} } = {}) {
  const origin = new URL(base);
  const test = testOrigin();
  return async function send(path, { method = "GET", headers: more = {}, body = null, timeout = 30_000 } = {}) {
    const target = test && origin.protocol === "https:" ? new URL(`${test}/host/${origin.hostname}${path}`) : new URL(path, origin);
    const address = dns && target.protocol === "https:" ? await dns.address(target.hostname) : null;
    if (dns && target.protocol === "https:" && address === null) throw new Error(`${target.hostname} has no address yet`);
    const data = body === null ? null : Buffer.from(typeof body === "string" ? body : JSON.stringify(body));
    const all = { ...headers, ...(data ? { "Content-Type": "application/json", "Content-Length": String(data.length) } : {}), ...more };
    return new Promise((resolve, reject) => {
      const request = (target.protocol === "https:" ? https : http).request(
        target,
        { method, headers: all, agent: false, timeout, ...(address ? { lookup: (_n, o, done) => (o.all ? done(null, [{ address, family: 4 }]) : done(null, address, 4)) } : {}) },
        (answer) => {
          const chunks = [];
          let size = 0;
          answer.on("data", (chunk) => {
            size += chunk.length;
            if (size > MAX_BODY) request.destroy(new Error("the answer is too long"));
            else chunks.push(chunk);
          });
          answer.on("error", reject);
          answer.on("end", () => {
            const bytes = Buffer.concat(chunks);
            let json = null;
            if (/json/.test(answer.headers["content-type"] ?? "")) {
              try {
                json = JSON.parse(bytes.toString("utf8"));
              } catch {
                // the check that needs it says so
              }
            }
            resolve({ status: answer.statusCode, headers: answer.headers, bytes, text: bytes.toString("utf8"), json });
          });
        },
      );
      request.on("timeout", () => request.destroy(new Error("no answer in time")));
      request.on("error", reject);
      if (data) request.write(data);
      request.end();
    });
  };
}
