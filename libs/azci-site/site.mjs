// The page shell of the AzCI hosts: tools.azlin.io (with its page /check), ci.azlin.io, proxy.azlin.io and cache.azlin.io.
//
// ONE file. The Worker azci-tools and the Worker azci-cache import it, and wrangler bundles it into each of them, so that the
// four hosts have the same header, the same single column, the same fonts, spacing, code blocks, lists and footer. A host
// brings its own content (the body) and its own privacy sentence. The page is plain HTML with one inline style block: no
// script (the CI file checker adds its own module script on its own page), no web font, no image, no link to another site.

export const HOSTS = [
  ["ci.azlin.io", "install azci"],
  ["proxy.azlin.io", "install azproxy"],
  ["tools.azlin.io", "the tool store"],
  ["cache.azlin.io", "the compile cache"],
];

// What a page of this shell needs from a browser: its own inline style only.
export const PAGE_CSP = "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'";

const STYLE = `
:root { color-scheme: light dark; --fg: #1d1d20; --muted: #5b5d66; --bg: #ffffff; --soft: #f2f3f5; --line: #d9dce1; --accent: #0a58ad; }
@media (prefers-color-scheme: dark) {
  :root { --fg: #e9e9ec; --muted: #a2a4ad; --bg: #17181b; --soft: #212226; --line: #373940; --accent: #7fb8f6; }
}
* { box-sizing: border-box; }
html { -webkit-text-size-adjust: 100%; text-size-adjust: 100%; }
body { margin: 0; background: var(--bg); color: var(--fg); font: 16px/1.6 system-ui, -apple-system, "Segoe UI", sans-serif; }
header, main, footer { max-width: 46rem; margin: 0 auto; padding-left: 1rem; padding-right: 1rem; }
header { padding-top: 1.2rem; padding-bottom: 0.9rem; border-bottom: 1px solid var(--line); }
header .host { color: var(--fg); font-size: 1.35rem; font-weight: 700; text-decoration: none; overflow-wrap: anywhere; }
header p { margin: 0.1rem 0 0; color: var(--muted); }
main { padding-top: 0.6rem; padding-bottom: 2rem; min-width: 0; }
h1 { font-size: 1.7rem; line-height: 1.25; margin: 1.2rem 0 0.6rem; }
h2 { font-size: 1.2rem; line-height: 1.3; margin: 2rem 0 0.3rem; padding-top: 0.2rem; }
p, ul, ol { margin: 0.7rem 0; }
ul, ol { padding-left: 1.4rem; }
li { margin: 0.3rem 0; }
a { color: var(--accent); }
code, pre { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }
code { font-size: 0.9em; background: var(--soft); padding: 0.05rem 0.3rem; border-radius: 0.25rem; overflow-wrap: anywhere; }
pre { margin: 0.8rem 0; padding: 0.7rem 0.9rem; background: var(--soft); border: 1px solid var(--line); border-radius: 0.4rem; font-size: 0.88rem; line-height: 1.45; overflow-x: auto; max-width: 100%; }
pre code { background: none; padding: 0; font-size: inherit; overflow-wrap: normal; }
table { display: block; max-width: 100%; overflow-x: auto; border-collapse: collapse; margin: 0.8rem 0; }
th, td { padding: 0.3rem 0.9rem 0.3rem 0; text-align: left; border-bottom: 1px solid var(--line); }
footer { margin-top: 1rem; padding-top: 1rem; padding-bottom: 2rem; border-top: 1px solid var(--line); color: var(--muted); font-size: 0.9rem; }
footer p { margin: 0.4rem 0; }
`;

export function escapeHtml(text) {
  return String(text).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
}

// The whole page. `host` is the host that answers, `about` one line under its name, `heading` the h1, `body` the HTML of the host's
// own content (the part of the page the host writes), `privacy` one plain sentence about what the host keeps. `css` is more rules for
// the one style block, `bodyId` and `moduleScript` are for the page of the CI file checker only.
export function shell({ host, about, title, heading, body, privacy, css = "", bodyId = "", moduleScript = "" }) {
  const hosts = HOSTS.map(([name, what]) => (name === host ? `<strong>${escapeHtml(name)}</strong> (${escapeHtml(what)})` : `${escapeHtml(name)} (${escapeHtml(what)})`));
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escapeHtml(title)}</title>
<style>${STYLE}${css}</style>
</head>
<body${bodyId ? ` id="${escapeHtml(bodyId)}"` : ""}>
<header>
<a class="host" href="/">${escapeHtml(host)}</a>
<p>${escapeHtml(about)}</p>
</header>
<main>
<h1>${escapeHtml(heading)}</h1>
${body}
</main>
<footer>
<p>Privacy: ${escapeHtml(privacy)}</p>
<p>The hosts of AzCI: ${hosts.join(", ")}.</p>
</footer>
${moduleScript ? `<script type="module" src="${escapeHtml(moduleScript)}"></script>\n` : ""}</body>
</html>
`;
}
