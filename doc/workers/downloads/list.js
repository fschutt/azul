// The list of the files: what it may hold, and how the Worker reads it. Pure functions.
//
// The object `list/current.json` of the bucket is {"list": "<the signed text>", "sig": "<base64>", "origins": {...}}. It is one
// object, so the three change together.
//
// The signed text says what the files are, and anybody may read it:
//
//   {"kind": "azlin-downloads", "schema": 1, "serial": 1797888961, "files": {
//     "docs/AzWriter-linux.tar.gz": {"size": 123, "sha256": "<64 hex digits>"}}}
//
// The origins say where the Worker gets them, and it shows them to nobody:
//
//   {"docs/AzWriter-linux.tar.gz": {"r2": true, "github": {"repo": "fschutt/azul", "tag": "0.2.0", "name": "AzWriter-linux.tar.gz"}}}
//
// `r2`: the bucket has the bytes, as `sha256/<sha256>`. `github`: the release has them. A file has one of the two or both. The origins
// are not signed: a wrong one can only lead to bytes that do not fit the signed SHA-256, and only to a repository of ours.

// The release key signs other lists too. The kind is in the signed text, so none of them passes for this one.
export const KIND = "azlin-downloads";
export const SCHEMA = 1;
export const LIST_KEY = "list/current.json";
export const MAX_LIST_BYTES = 4 * 1024 * 1024;
export const MAX_FILES = 5000;

const APP = "[a-z0-9][a-z0-9-]{0,39}";
const FILE = "[A-Za-z0-9][A-Za-z0-9._+-]{0,127}";
const PATH = new RegExp(`^${APP}/${FILE}$`);
const SHA256 = /^[0-9a-f]{64}$/;
const REPO = /^[A-Za-z0-9][A-Za-z0-9-]{0,38}\/[A-Za-z0-9._-]{1,100}$/;
const TAG = /^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$/;

export const isPath = (path) => typeof path === "string" && PATH.test(path);
export const objectKey = (sha256) => `sha256/${sha256}`;

const isObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const plainName = (name) => typeof name === "string" && new RegExp(`^${FILE}$`).test(name);

/** What is wrong with the signed list, as lines. Empty: nothing. */
export function problems(list) {
  if (!isObject(list) || list.kind !== KIND || list.schema !== SCHEMA) return [`the list is not of the kind ${KIND}, schema ${SCHEMA}`];
  const out = [];
  if (!Number.isSafeInteger(list.serial) || list.serial < 1) out.push("the list has no serial number");
  if (!isObject(list.files)) return [...out, "the list has no files"];
  const entries = Object.entries(list.files);
  if (entries.length > MAX_FILES) out.push(`the list has ${entries.length} files, more than ${MAX_FILES}`);
  for (const [path, file] of entries.slice(0, MAX_FILES)) {
    if (!isPath(path)) out.push(`${path.slice(0, 80)}: not <app>/<file>`);
    else if (!isObject(file)) out.push(`${path}: no entry`);
    else {
      if (!Number.isSafeInteger(file.size) || file.size < 1) out.push(`${path}: no size`);
      if (!SHA256.test(file.sha256 ?? "")) out.push(`${path}: no SHA-256`);
    }
  }
  return out;
}

/** What is wrong with the origins of a list without problems. `repos`: the repositories a file may come from. */
export function originProblems(list, origins, repos) {
  if (!isObject(origins)) return ["there are no origins"];
  const out = [];
  for (const path of Object.keys(list.files)) {
    const from = Object.hasOwn(origins, path) ? origins[path] : null;
    const g = from?.github;
    if (!isObject(from) || (from.r2 !== true && g === undefined)) out.push(`${path}: no copy anywhere`);
    else if (g !== undefined && !(isObject(g) && REPO.test(g.repo ?? "") && TAG.test(g.tag ?? "") && plainName(g.name))) out.push(`${path}: its release is not repo, tag and name`);
    else if (g !== undefined && !repos.has(g.repo)) out.push(`${path}: ${g.repo} is not one of our repositories`);
  }
  return out;
}

export function parseRepos(text) {
  return new Set(
    String(text ?? "")
      .split(",")
      .map((s) => s.trim())
      .filter((s) => REPO.test(s)),
  );
}

/** The object of the bucket as {serial, text, sig, files}, each file with its origin. An Error says what is wrong. */
export function readBundle(bundleText, repos) {
  const bundle = JSON.parse(bundleText);
  if (!isObject(bundle) || typeof bundle.list !== "string" || typeof bundle.sig !== "string") {
    throw new Error("the list object is not {list, sig, origins}");
  }
  const list = JSON.parse(bundle.list);
  const [wrong] = [...problems(list), ...(problems(list).length === 0 ? originProblems(list, bundle.origins, repos) : [])];
  if (wrong) throw new Error(wrong);
  const sig = Uint8Array.from(atob(bundle.sig), (c) => c.charCodeAt(0));
  const files = new Map(Object.entries(list.files).map(([path, { size, sha256 }]) => [path, { size, sha256, r2: bundle.origins[path].r2 === true, github: bundle.origins[path].github }]));
  return { serial: list.serial, text: bundle.list, sig, files };
}

/** The object of the bucket for a signed text. */
export const makeBundle = (text, sig, origins) => JSON.stringify({ list: text, sig: btoa(String.fromCharCode(...sig)), origins });

/**
 * The bytes a Range header asks for: null (the whole file), {start, end} with both ends included, or "unsatisfiable".
 * Several ranges, another unit or a form that is not one: null, as RFC 9110 allows.
 */
export function parseRange(header, size) {
  const m = /^bytes=(\d{0,15})-(\d{0,15})$/i.exec((header ?? "").trim());
  if (!m || (m[1] === "" && m[2] === "")) return null;
  if (m[1] === "") {
    const last = Number(m[2]);
    return last === 0 ? "unsatisfiable" : { start: Math.max(0, size - last), end: size - 1 };
  }
  const start = Number(m[1]);
  const end = m[2] === "" ? size - 1 : Math.min(Number(m[2]), size - 1);
  if (m[2] !== "" && Number(m[2]) < start) return null;
  return start >= size ? "unsatisfiable" : { start, end };
}

/** Whether an If-None-Match or If-Range value names `etag`. */
export function names(header, etag) {
  if (header === null) return false;
  return header.split(",").some((v) => v.trim() === "*" || v.trim().replace(/^W\//, "") === etag);
}
