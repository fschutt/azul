// The page of https://tools.azlin.io/check: a text area, a file input and the script check.mjs, which the Worker serves on
// GET /check.js. The text is fixed here. Only the host of the install script comes in, from install/hosts.json, which the
// deploy checks.

import { shell } from "../../azci-site/site.mjs";

// The rules of this page only: the shared shell has the rest.
const CSS = `
textarea { display: block; width: 100%; height: 16rem; padding: 0.5rem; font: 0.88rem/1.4 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; color: inherit; background: var(--bg); border: 1px solid var(--line); border-radius: 0.4rem; }
button { font: inherit; padding: 0.35rem 1rem; border-radius: 0.4rem; border: 1px solid var(--line); background: var(--soft); color: inherit; }
input[type=file] { max-width: 100%; }
#result section h2 { font-size: 1.05rem; margin: 1.2rem 0 0.3rem; }
`;

const PRIVACY = "this page reads the file in your browser and keeps it there. The Worker answers read requests and uses the address of a caller to count the requests of one minute for the rate limit.";

export function checkPage(installHost) {
  const body = `<p>Paste a GitHub Actions workflow file or open one from your disk. The page says which jobs azci can run in its WASM lane, and for the other jobs what stops it.</p>
<p>The file is read in this page and stays in your browser. The page asks this host for one thing: the list of the tools in the store, so that it can show their versions.</p>
<p><label>Open a file: <input type="file" id="file" accept=".yml,.yaml,text/yaml"></label></p>
<p><textarea id="workflow" aria-label="The workflow file" spellcheck="false"></textarea></p>
<p><button type="button" id="check">Check</button></p>
<div id="result" aria-live="polite"></div>
<h2>What the answers mean</h2>
<ul>
<li>ready for the WASM lane: every program and action of the job is a tool of the store or is done by azci itself.</li>
<li>needs a tool the store does not have: the job uses a program or an action whose tool is still to be added to the store. The step and the name are shown.</li>
<li>needs a native node: the job runs on another system, or a step needs a machine of its own, or a step reaches the network.</li>
<li>GitHub-only: the job reads a secret, a GitHub context or a variable that only GitHub sets.</li>
<li>cannot be told from the file alone: the job calls a script or an action of your checkout, or a program that is made up when it runs.</li>
</ul>
<h2>azci check gives the exact answer</h2>
<p>This page is short on purpose. It reads the file alone. azci check also reads the scripts and actions of your checkout, the packages of apt steps and the event of a run.</p>
<p>Install azci on Linux or macOS:</p>
<pre>curl -fsSL https://${installHost}/install.sh | bash</pre>
<p>Install azci on Windows, in PowerShell:</p>
<pre>irm https://${installHost}/install.ps1 | iex</pre>
<p>Then check a file:</p>
<pre>azci check .github/workflows/ci.yml</pre>`;
  return shell({
    host: "tools.azlin.io",
    about: "the tool store of AzCI",
    title: "Check a CI file: tools.azlin.io",
    heading: "Check a CI file",
    body,
    privacy: PRIVACY,
    css: CSS,
    bodyId: "check-page",
    moduleScript: "/check.js",
  });
}
