// What the signer signs, and what it refuses: the allow-list of ../src/policy.rs, in JavaScript, because the core crate behind
// the Rust one does not build for a Worker. Both read the same three template files, and both must give the answers of
// test/policy_vectors.json (here test/policy.test.js, there src/policy_vectors_tests.rs). Change the two together.

import mailStalwart from "../../../libs/workspace-core/templates/azlin.io.mail-stalwart.json" with { type: "json" };
import pagesProxy from "../../../libs/workspace-core/templates/azlin.io.pages-proxy.json" with { type: "json" };
import pagesProxyTwo from "../../../libs/workspace-core/templates/azlin.io.pages-proxy-2.json" with { type: "json" };

export const REDIRECT_URI = "https://workspace.azlin.io/domainconnect/done";
export const MAX_QUERY_BYTES = 4096;
const MAX_PARAMETERS = 16;
const MAX_NAME_BYTES = 32;
const MAX_STATE_BYTES = 128;
const BASE_PARAMETERS = new Set(["domain", "host", "redirect_uri", "state", "groupId"]);
const RESERVED_VARIABLES = new Set(["fqdn", "domain", "host"]);

const utf8 = new TextEncoder();
const byteLength = (text) => utf8.encode(text).length;

/** Why a query is refused: a fixed word, and the name of the parameter when it is a plain short one. Never a value. */
export class Refusal extends Error {
  constructor(reason, parameter = null) {
    super(reason);
    this.reason = reason;
    this.parameter = parameter !== null && /^[A-Za-z0-9_]{1,32}$/.test(parameter) ? parameter : null;
  }
}

/** The variables (`%name%`) and the groups of a template. */
function readTemplate(id, template) {
  const variables = new Set();
  const groups = new Set();
  for (const record of template.records) {
    for (const [name, value] of Object.entries(record)) {
      if (typeof value !== "string") continue;
      if (name === "groupId") groups.add(value);
      else for (const [, variable] of value.matchAll(/%([^%]*)%/g)) if (/^[A-Za-z0-9_]+$/.test(variable) && !RESERVED_VARIABLES.has(variable)) variables.add(variable);
    }
  }
  return { id, variables, groups };
}

const SERVICES = [
  readTemplate("mail-stalwart", mailStalwart),
  readTemplate("pages-proxy", pagesProxy),
  readTemplate("pages-proxy-2", pagesProxyTwo),
];

/** Every variable of the templates (a test compares them with the rules below). */
export const templateVariables = () => [...new Set(SERVICES.flatMap((s) => [...s.variables]))].sort();

/** As Python's `quote_plus` writes it: letters, digits and `-._~` stay, a space is `+`, every other byte is `%XX`. */
export function percentEncode(value) {
  let out = "";
  for (const byte of utf8.encode(value)) {
    const c = String.fromCharCode(byte);
    if (/[A-Za-z0-9._~-]/.test(c)) out += c;
    else out += byte === 0x20 ? "+" : `%${byte.toString(16).toUpperCase().padStart(2, "0")}`;
  }
  return out;
}

/** `%XX` and `+` as `unquote_plus` reads them; null when an escape is broken or the bytes are not UTF-8. */
function decode(text) {
  const from = utf8.encode(text);
  const out = [];
  for (let i = 0; i < from.length; i += 1) {
    if (from[i] === 0x2b) out.push(0x20);
    else if (from[i] === 0x25) {
      const hex = String.fromCharCode(...from.subarray(i + 1, i + 3));
      // `+F` is a number for the Rust side as well. The form is refused one step later, as not canonical.
      if (!/^(?:[0-9a-fA-F]{2}|\+[0-9a-fA-F])$/.test(hex)) return null;
      out.push(Number.parseInt(hex, 16));
      i += 2;
    } else out.push(from[i]);
  }
  try {
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(Uint8Array.from(out));
  } catch {
    return null;
  }
}

function readPairs(query) {
  const pairs = [];
  for (const pair of query.split("&")) {
    if (pairs.length >= MAX_PARAMETERS) throw new Refusal("query-too-many");
    const at = pair.indexOf("=");
    if (at < 0) throw new Refusal("query-form");
    const rawName = pair.slice(0, at);
    if (rawName === "" || byteLength(rawName) > MAX_NAME_BYTES) throw new Refusal("query-form");
    const name = decode(rawName);
    const value = name === null ? null : decode(pair.slice(at + 1));
    if (value === null) throw new Refusal("query-encoding");
    if (pairs.some(([n]) => n === name)) throw new Refusal("parameter-twice", name);
    pairs.push([name, value]);
  }
  return pairs;
}

/** The order of the bytes, which is the order the app sorts in. */
function compareBytes(a, b) {
  const x = utf8.encode(a);
  const y = utf8.encode(b);
  for (let i = 0; i < Math.min(x.length, y.length); i += 1) if (x[i] !== y[i]) return x[i] - y[i];
  return x.length - y.length;
}

const label = (text) => /^(?!-)[a-z0-9-]{1,63}$/.test(text) && !text.endsWith("-");
const hostLabel = (text) => /^(?!-)[a-z0-9_-]{1,63}$/.test(text) && !text.endsWith("-");

function validDomain(name) {
  const labels = name.split(".");
  return name.length <= 253 && labels.length >= 2 && labels.every(label) && !/^[0-9]+$/.test(labels.at(-1));
}

const validHost = (host) => host.length <= 253 && host.split(".").every(hostLabel);
const validState = (state) => state.length <= MAX_STATE_BYTES && /^[A-Za-z0-9._~-]+$/.test(state);

/** An IPv4 address as four plain numbers, not unspecified, loopback, link-local, multicast or broadcast. */
function validIp(text) {
  const parts = text.split(".");
  if (parts.length !== 4 || !parts.every((p) => /^(?:0|[1-9][0-9]{0,2})$/.test(p) && Number(p) <= 255)) return false;
  const [a, b] = parts.map(Number);
  return text !== "0.0.0.0" && a !== 127 && !(a >= 224 && a <= 239) && text !== "255.255.255.255" && !(a === 169 && b === 254);
}

const selector = (v) => /^[A-Za-z0-9-]{1,63}$/.test(v);
const base64Text = (v, max) => v.length <= max && /^[A-Za-z0-9+/=]+$/.test(v);

/** The rule of each variable, by its name. A variable without a rule is refused. */
export const RULES = new Map([
  ["ip", validIp],
  ["ip2", validIp],
  ["dkimselector", selector],
  ["dkimedselector", selector],
  ["dkimrsakey", (v) => base64Text(v, 1024)],
  ["dkimedkey", (v) => base64Text(v, 128)],
  ["dmarcpolicy", (v) => v === "none" || v === "quarantine" || v === "reject"],
]);

/** The id of the template the query is for. Throws a `Refusal` when our app could not have built it. */
export function checkQuery(query) {
  if (query === "") throw new Refusal("query-empty");
  if (byteLength(query) > MAX_QUERY_BYTES) throw new Refusal("query-too-long");
  const pairs = readPairs(query);
  const canonical = [...pairs]
    .sort((x, y) => compareBytes(x[0], y[0]))
    .map(([n, v]) => `${percentEncode(n)}=${percentEncode(v)}`)
    .join("&");
  if (canonical !== query) throw new Refusal("query-not-canonical");

  const values = new Map(pairs);
  for (const name of values.keys()) {
    if (!BASE_PARAMETERS.has(name) && !SERVICES.some((s) => s.variables.has(name))) throw new Refusal("parameter-unknown", name);
  }
  if (values.get("redirect_uri") !== REDIRECT_URI) throw new Refusal("redirect-uri");
  if (!values.has("domain")) throw new Refusal("parameter-missing", "domain");
  if (!validDomain(values.get("domain"))) throw new Refusal("value", "domain");
  if (values.has("host") && !validHost(values.get("host"))) throw new Refusal("value", "host");
  if (values.has("state") && !validState(values.get("state"))) throw new Refusal("value", "state");

  const variables = [...values.keys()].filter((n) => !BASE_PARAMETERS.has(n));
  const service = SERVICES.find((s) => s.variables.size === variables.length && variables.every((n) => s.variables.has(n)));
  if (!service) throw new Refusal("no-template");
  for (const name of variables) if (!RULES.get(name)?.(values.get(name))) throw new Refusal("value", name);
  if (values.has("groupId") && !values.get("groupId").split(",").every((g) => service.groups.has(g))) throw new Refusal("value", "groupId");
  return service.id;
}
