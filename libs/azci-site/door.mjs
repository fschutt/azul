// What the Workers of tools.azlin.io, ci.azlin.io, proxy.azlin.io and cache.azlin.io refuse at the door, before they ask a database or a cache.
// Both Workers import this file.

const refuse = (status, text) => new Response(`${text}\n`, { status, headers: { "cache-control": "no-store" } });

// Over http, whoever is on the way can answer in our place, for example the owner of a Wi-Fi: a line that pipes our install script into bash then runs what
// they send. A Worker cannot stop them. But a line without https:// ends with an error here, so nobody writes one down, sees it work and passes it on. A page
// goes to https by itself. The text begins with `#`: bash and PowerShell read it as a comment.
//
// The answer to a request over http, or null for one over https.
export function overHttp(url) {
  const safe = new URL(url);
  if (safe.protocol !== "http:") return null;
  safe.protocol = "https:";
  if (safe.pathname === "/") return new Response(null, { status: 301, headers: { location: safe.href } });
  return refuse(403, `# This address answers over https only: ${safe.href}`);
}

// A path has the parameters that its Worker knows, each of them once. `/?1`, `/?2`, `/?3` are not three pages: when they were, everybody could make the Worker
// ask its database a hundred times for one page, and the owner of the database pays for it.
//
// The answer to a request with another parameter, or null when all are known.
export function unknownQuery(url, known = []) {
  const names = [...new URL(url).searchParams.keys()];
  if (names.every((name, at) => known.includes(name) && names.indexOf(name) === at)) return null;
  return refuse(404, known.length === 0 ? "This path takes no parameters." : `This path takes these parameters, each once: ${known.join(", ")}.`);
}
