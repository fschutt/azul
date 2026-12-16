// The page of https://tools.azlin.io/check: a text area, a file input and the script check.mjs, which the Worker serves on
// GET /check.js. The text is fixed here. Only the host of the install script comes in, from install/hosts.json, which the
// deploy checks.

export function checkPage(installHost) {
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Check a CI file: tools.azlin.io</title>
<style>
body { font: 16px/1.5 system-ui, sans-serif; max-width: 52rem; margin: 2rem auto; padding: 0 1rem; }
textarea { width: 100%; box-sizing: border-box; height: 16rem; font: 14px/1.4 ui-monospace, monospace; }
pre { background: #f2f2f2; padding: 0.6rem; overflow-x: auto; }
section h2 { font-size: 1.05rem; margin: 1.2rem 0 0.3rem; }
</style>
</head>
<body id="check-page">
<h1>Check a CI file</h1>
<p>Paste a GitHub Actions workflow file or open one from your disk. The page says which jobs azci can run in its WASM lane, and for the other jobs what stops it.</p>
<p>The file is read in this page and is never sent anywhere. The page asks this host for one thing: the list of the tools in the store, so that it can show their versions.</p>
<p><label>Open a file: <input type="file" id="file" accept=".yml,.yaml,text/yaml"></label></p>
<p><textarea id="workflow" aria-label="The workflow file" spellcheck="false"></textarea></p>
<p><button type="button" id="check">Check</button></p>
<div id="result" aria-live="polite"></div>
<h2>What the answers mean</h2>
<ul>
<li>ready for the WASM lane: every program and action of the job is a tool of the store or is done by azci itself.</li>
<li>needs a tool the store does not have: a step uses a program or an action that no tool of the store stands for. The step and the name are shown.</li>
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
<pre>azci check .github/workflows/ci.yml</pre>
<script type="module" src="/check.js"></script>
</body>
</html>
`;
}
