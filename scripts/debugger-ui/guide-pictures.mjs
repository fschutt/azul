// The five pictures of the guide page "GUI Builder" (doc/guide/en/architecture/gui-builder.md), from the real AzBuilder.
//
//     node scripts/debugger-ui/guide-pictures.mjs --out <dir> [--project <dir>] [--app <path>] [--lib <dir>] [--chrome <path>]
//
// Starts AzBuilder windowless with its debug server, opens the page it serves in a headless Chrome of its own, builds a
// small form over the debug server and writes one PNG per picture (1470 x 785 at 2x, the dark page): debugger-initial,
// builder-project, slash-commands, debugger-e2e and component-library. A picture is taken when the page shows what it is
// of, and a page that does not get there ends the run. The project folder is made by the run, and its path stands in two
// pictures: --project names it (default: signup beside <dir>). A folder that is there already is replaced only when it is such a project.
//
// Needs node >= 21 (global WebSocket) and a Chrome / Chromium / Edge binary. Exit code 0 = five pictures.

import path from 'node:path';
import fs from 'node:fs';
import { spawn } from 'node:child_process';
import { ROOT, argVal, startChrome, stopChrome, openPage, waitFor } from './lib/smoke.mjs';
import * as debugKey from '../debug_key.mjs';

const APP = path.resolve(argVal('--app') || path.join(ROOT, 'target/release/AzBuilder'));
const LIB = path.resolve(argVal('--lib') || path.join(ROOT, 'target/azul-lib'));
const OUT = path.resolve(argVal('--out') || 'guide-pictures');
const PORT = 18000 + Math.floor(Math.random() * 2000);
const BASE = `http://127.0.0.1:${PORT}`;
const WIDTH = 1470, HEIGHT = 785;

const CSS = `body { padding: 24px; font-family: sans-serif; background: #24272b; }
.form { display: flex; flex-direction: column; gap: 12px; max-width: 320px; }
button { padding: 8px 16px; }
`;

/** One op straight to the app's debug server. */
async function op(msg) {
    const res = await debugKey.ask(PORT, '/', { method: 'POST', body: JSON.stringify(msg) });
    const json = await res.json();
    if (json.status !== 'ok') throw new Error(`${msg.op}: ${json.message || JSON.stringify(json).slice(0, 200)}`);
    return json.data && json.data.value !== undefined ? json.data.value : (json.data || null);
}

async function startApp() {
    if (!fs.existsSync(APP)) throw new Error(`no app at ${APP}`);
    const env = Object.assign({}, process.env, { AZ_BACKEND: 'headless', ...debugKey.env(PORT), DYLD_LIBRARY_PATH: LIB, LD_LIBRARY_PATH: LIB });
    const log = [];
    const proc = spawn(APP, [], { env, stdio: ['ignore', 'pipe', 'pipe'] });
    proc.stdout.on('data', (d) => log.push(String(d)));
    proc.stderr.on('data', (d) => log.push(String(d)));
    for (let i = 0; i < 300; i++) {
        if (proc.exitCode !== null) throw new Error(`the app exited (${proc.exitCode}):\n${log.join('').slice(-2000)}`);
        try { await op({ op: 'get_state' }); return proc; } catch { /* not yet */ }
        await new Promise((r) => setTimeout(r, 100));
    }
    proc.kill();
    throw new Error(`no debug server on ${BASE}:\n${log.join('').slice(-2000)}`);
}

async function until(cdp, what, expr, ms = 20000) {
    if (!await waitFor(cdp, expr, ms)) throw new Error(`the page never showed ${what}`);
}

async function picture(cdp, name, clip) {
    // the scroll bars, the thumbnails and the status line have settled
    await new Promise((r) => setTimeout(r, 700));
    const r = await cdp.send('Page.captureScreenshot', { format: 'png', ...(clip ? { clip: { ...clip, scale: 1 } } : {}) });
    const file = path.join(OUT, `${name}.png`);
    fs.writeFileSync(file, Buffer.from(r.data, 'base64'));
    console.log(`picture ${file} (${fs.statSync(file).size} bytes)`);
}

/** Loads the page again and waits for its document tree. A reload empties the terminal. */
async function ready(cdp) {
    await cdp.send('Page.navigate', { url: BASE + '/' });
    await until(cdp, 'the document view with a palette', `typeof app !== 'undefined' && !!window.azDnd && !!window.azProject
        && azDnd.state.mode === 'document' && document.querySelectorAll('.azb-card').length > 0
        && document.querySelectorAll('.azb-row').length > 0`);
}

async function main() {
    fs.mkdirSync(OUT, { recursive: true });
    const project = path.resolve(argVal('--project') || path.join(path.dirname(OUT), 'signup'));
    if (fs.existsSync(project) && !fs.existsSync(path.join(project, 'azul-project.json'))) throw new Error(`${project} is there and is no project of AzBuilder`);
    fs.rmSync(project, { recursive: true, force: true });
    const proc = await startApp();
    const chrome = await startChrome();
    let cdp;
    try {
        const insert = (parent, component, attrs) => op({ op: 'builder_insert', parent, library: 'builtin', component, attrs });
        await insert(0, 'div', { class: 'form' });
        await insert(1, 'h1', { text: 'Create an account' });
        await insert(1, 'p', { text: 'Your name and your e-mail address are enough.' });
        await insert(1, 'input', { placeholder: 'Name' });
        await insert(1, 'input', { placeholder: 'E-mail' });
        await insert(1, 'button', { text: 'Sign up' });
        await op({ op: 'builder_set_stylesheet', css: CSS });

        cdp = await openPage(chrome, 'about:blank');
        await debugKey.letIn(cdp, PORT);
        await cdp.send('Emulation.setDeviceMetricsOverride', { width: WIDTH, height: HEIGHT, deviceScaleFactor: 2, mobile: false });
        await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] });
        await op({ op: 'set_mode', mode: 'dark' }).catch(() => null);
        await ready(cdp);

        // the Inspector: the document tree, the palette, the details of the button
        await cdp.eval(`document.querySelector('.azb-row[data-uid="6"]').click(); true`);
        await until(cdp, 'the details of the button', `/button/i.test(document.getElementById('node-detail-panel').textContent)`);
        await picture(cdp, 'debugger-initial');

        // the terminal with the commands of a slash
        await cdp.eval(`(() => { const i = document.getElementById('terminal-cmd'); i.focus(); i.value = '/get_node'; app.handlers.terminalInput(i); return true; })()`);
        await until(cdp, 'the commands', `document.querySelectorAll('.autocomplete-item').length > 2`);
        const at = await cdp.eval(`(() => { const a = document.getElementById('autocomplete-popup').getBoundingClientRect(), b = document.getElementById('bottom-panel').getBoundingClientRect();
            const top = Math.max(0, Math.min(a.top, b.top) - 6); return { x: b.left, y: top, width: b.width, height: b.bottom - top }; })()`);
        await picture(cdp, 'slash-commands', at);

        // the Project view: the tree, the stylesheet in the editor
        await cdp.eval(`(() => { const i = document.getElementById('terminal-cmd'); i.value = ''; i.blur(); azProject.open(${JSON.stringify(project)}, true); return true; })()`);
        await until(cdp, 'the project', `!!(azProject.state.info && azProject.state.info.open)`);
        await op({ op: 'project_write_file', path: 'styles/app.css', content: CSS });
        await cdp.eval(`azProject.save().then(() => azProject.refresh()).then(() => azProject.openFile('styles/app.css')); true`);
        await until(cdp, 'the stylesheet', `!!document.querySelector('.azp-tab.active[data-path="styles/app.css"]')`);
        await picture(cdp, 'builder-project');

        // the test designer: a test of the form that has run
        await cdp.eval(`(() => {
            app.handlers.newTest();
            const t = app.state.tests.find(t => t.id === app.state.activeTestId);
            t.name = 'Sign up'; t.steps = [
                { op: 'assert_exists', params: { selector: '.form' }, breakpoint: false },
                { op: 'click', params: { selector: 'button' }, breakpoint: false },
                { op: 'wait_frame', params: {}, breakpoint: false },
                { op: 'assert_text', params: { selector: 'h1', expected: 'Create an account' }, breakpoint: false },
                { op: 'take_screenshot', params: {}, breakpoint: false } ];
            app.handlers.selectTest(t.id); app.runner.run(); return true; })()`);
        await until(cdp, 'the test with all of its steps passed', `(() => { const t = app.state.tests.find(t => t.id === app.state.activeTestId);
            return t.steps.every(s => s.status === 'pass'); })()`);
        await cdp.eval(`(() => { const s = document.querySelectorAll('#steps-container > *'); if (s[3]) s[3].click(); return true; })()`);
        await picture(cdp, 'debugger-e2e');

        // the Components view with the button and its preview
        await cdp.eval(`app.ui.switchView('components'); true`);
        await until(cdp, 'the components', `document.querySelectorAll('#component-list-container .list-item').length > 20`);
        await cdp.eval(`(() => { const i = [...document.querySelectorAll('#component-list-container .list-item')].find(e => e.textContent.trim() === 'Button'); i.scrollIntoView({ block: 'center' }); i.click(); return true; })()`);
        await until(cdp, 'the preview of the button', `!!document.querySelector('#component-detail-right img')`);
        await picture(cdp, 'component-library');
        const faults = cdp.exceptions.map((e) => e.text);
        if (faults.length) throw new Error('the page threw: ' + faults.slice(0, 3).join(' | '));
    } catch (e) {
        if (cdp) { try { fs.writeFileSync(path.join(OUT, 'last.png'), await cdp.screenshot()); } catch { /* no page */ } }
        throw e;
    } finally {
        if (cdp) cdp.close();
        await stopChrome(chrome);
        proc.kill();
    }
}

main().then(() => process.exit(0), (e) => { console.error('FAIL ' + e.message); process.exit(1); });
