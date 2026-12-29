// What the page makes of a project that somebody else wrote.
//
//     node dll/src/desktop/shell2/common/debugger/debugger-page.test.js
//
// No dependencies. debugger.js runs here against a stand-in for the page that keeps the markup it is given. Every test puts a text into
// a field of a project that would be code in a careless page, and looks at the elements that a browser would make of the markup.
// The second wall, the policy under which the browser runs no script of the page's text, is tested in debug_server/platform_test.rs.
'use strict';

const assert = require('assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

let failed = 0;
let passed = 0;
const waiting = [];
function test(name, fn) {
    waiting.push(async () => {
        try {
            await fn();
            passed++;
            console.log('ok   ' + name);
        } catch (e) {
            failed++;
            console.log('FAIL ' + name + '\n     ' + (e && e.message ? e.message : e));
        }
    });
}

/** An element of the stand-in: it keeps its markup and its children. */
function element() {
    return {
        innerHTML: '', textContent: '', dataset: {}, style: {}, children: [], value: '',
        classList: { add() {}, remove() {}, toggle() {}, contains() { return false; } },
        appendChild(child) { this.children.push(child); return child; },
        querySelectorAll() { return []; },
        querySelector() { return null; },
        addEventListener() {},
        setAttribute() {},
    };
}

/** The page's script with a page that is not there: `{ app, ACTIONS, wire, testsOfImport, byId, posted, asked }`. The page lies at
 *  `pathname` of its server. */
function page(pathname = '/') {
    const byId = {};
    const posted = [];
    const asked = [];
    const source = fs.readFileSync(path.join(__dirname, 'debugger.js'), 'utf8');
    const start = source.indexOf('\nwire(document);');
    assert.ok(start > 0, 'debugger.js connects the page at its end');
    const window = { location: { origin: 'http://127.0.0.1:1', port: '1', pathname } };
    const context = vm.createContext({
        window, console, setTimeout, performance,
        confirm: () => true,
        alert: (why) => { throw new Error(why); },
        // a chosen file is `{ name, text }`
        FileReader: class {
            readAsText(file) { this.onload({ target: { result: file.text } }); }
        },
        localStorage: { getItem() { return null; }, setItem() {} },
        document: {
            getElementById(id) { return byId[id] || (byId[id] = element()); },
            createElement: element,
            querySelectorAll() { return []; },
            querySelector() { return null; },
            addEventListener() {},
        },
        fetch: async (url, request) => {
            asked.push(url);
            posted.push(JSON.parse(request.body));
            return { json: async () => ({ status: 'ok' }) };
        },
    });
    const parts = vm.runInContext(source.slice(0, start) + '\n;({ app, ACTIONS, wire, testsOfImport });', context);
    return Object.assign({ byId, posted, asked }, parts);
}

/** The elements of a markup as a browser reads it: `[{ tag, attrs }]`. */
function elementsOf(html) {
    const found = [];
    const tag = /<([a-zA-Z][^\s\/>]*)((?:[^>"']|"[^"]*"|'[^']*')*)>/g;
    for (let m; (m = tag.exec(html)) !== null;) {
        const attrs = {};
        const attr = /([^\s=\/"']+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"']+)))?/g;
        for (let a; (a = attr.exec(m[2])) !== null;) attrs[a[1].toLowerCase()] = a[2] !== undefined ? a[2] : a[3] !== undefined ? a[3] : a[4];
        found.push({ tag: m[1].toLowerCase(), attrs });
    }
    return found;
}

function markupOf(node) {
    return node.innerHTML + node.children.map(markupOf).join('');
}

/** No element holds code, and none came out of the text of the project. */
function noCode(html) {
    for (const { tag, attrs } of elementsOf(html)) {
        assert.ok(!('data-hostile' in attrs), 'a text became the element <' + tag + '>');
        for (const name of Object.keys(attrs)) assert.ok(!name.startsWith('on'), '<' + tag + '> holds code in ' + name);
        assert.ok(tag !== 'script', 'a script in the markup');
    }
}

// What each field below holds. The first ends a quoted text inside an attribute, the others are elements of their own.
const HOSTILE = [
    "x'+fetch('/')+'",
    '"><img data-hostile src=x onerror=fetch("/")>',
    '<img data-hostile src=x onerror=fetch("/")>',
    '" onmouseover="fetch(1)" data-hostile="',
];

test('the reader of this test sees what a browser would see', () => {
    assert.throws(() => noCode('<div ondragstart="x"></div>'), /holds code/);
    assert.throws(() => noCode('<b>' + HOSTILE[2] + '</b>'), /became the element/);
    assert.throws(() => noCode('<i title="' + HOSTILE[3] + '"></i>'), /became the element|holds code/);
    noCode('<i title="&quot; onmouseover=1" data-on-click="newTest">a &lt;img&gt;</i>');
});

test('the name of a component is only a name', () => {
    for (const text of HOSTILE) {
        const p = page();
        p.app.state.selectedLibrary = text;
        p.app.handlers._renderComponentList([{ tag: text, display_name: text }]);
        noCode(markupOf(p.byId['component-list-container']));
    }
});

test('the results in an imported test are only texts', () => {
    for (const text of HOSTILE) {
        const p = page();
        p.app.state.tests = [{ id: 1, name: text, steps: [{ op: text, params: { a: text }, status: text, duration_ms: text, screenshot: text, error: text }] }];
        p.app.state.activeTestId = 1;
        p.app.ui.renderSteps();
        noCode(markupOf(p.byId['steps-container']));
        p.app.ui.showStepDetails(0);
        noCode(markupOf(p.byId['details-content']));
    }
});

test('an imported test brings its steps and no results', () => {
    const p = page();
    const steps = [{ op: 'click', params: { x: 1 }, breakpoint: true, screenshot: HOSTILE[1], duration_ms: HOSTILE[1], status: 'pass' }];
    const [one] = JSON.parse(JSON.stringify(p.testsOfImport([{ id: HOSTILE[1], name: 'A', path: 'tests/a.json', more: { setup: 1 }, steps }])));
    assert.deepStrictEqual(one.steps, [{ op: 'click', params: { x: 1 }, breakpoint: true }]);
    assert.strictEqual(one.name, 'A');
    assert.strictEqual(one.path, 'tests/a.json');
    assert.deepStrictEqual(one.more, { setup: 1 });
    assert.strictEqual(typeof one.id, 'number');
    assert.throws(() => p.testsOfImport('no list'), /not a list/);
});

test('the place of a function in the source is only a text', () => {
    for (const text of HOSTILE) {
        const p = page();
        const el = element();
        p.app.handlers._displayResolvedSymbol(el, '0x1', { symbol_name: text, source_file: text, source_line: text, hint: text, approximate: true });
        noCode(markupOf(el));
    }
});

test('a step of a test is sent as one, whatever its params say', async () => {
    const p = page();
    const steps = [
        { op: 'project_open', params: { path: '~', asked_by: 'person' } },
        { op: 'click', params: { op: 'project_write_file', path: '.zshrc', asked_by: 'person' } },
        { op: 'restore_snapshot', params: { alias: 'a' } },
    ];
    p.app.state.snapshots = { a: { folder: '/' } };
    for (const step of steps) {
        p.app.state.tests = [{ id: 1, name: 'A', steps: [step] }];
        p.app.state.activeTestId = 1;
        p.app.state.currentStepIndex = 0;
        p.app.state.executionStatus = 'running';
        await p.app.runner._loop();
        p.app.state.executionStatus = 'idle';
    }
    assert.deepStrictEqual(p.posted.map((request) => [request.op, request.asked_by]),
        [['project_open', 'test'], ['click', 'test'], ['set_app_state', 'test']]);
});

test('an imported project starts nothing', async () => {
    const p = page();
    const tests = [{ name: 'A', steps: [{ op: 'click', params: { x: 1 } }] }];
    p.app.handlers.handleProjectImport({ files: [{ name: 'theirs.json', text: JSON.stringify({ tests, snapshots: { a: {} } }) }], value: '' });
    await new Promise((done) => setTimeout(done, 0));
    assert.strictEqual(p.app.state.tests.length, 1);
    assert.strictEqual(p.app.state.executionStatus, 'idle');
    assert.deepStrictEqual(p.posted, []);
});

// The browser sends the cookie with the key to the folder of the run and to nothing beside it: a request to `/` comes without it and is refused.
test('the page asks the server in the folder that it lies in', async () => {
    const run = '/fedcba9876543210fedcba9876543210/';
    for (const [pathname, folder] of [[run, run], [run + 'index.html', run], ['/', '/'], ['/index.html', '/']]) {
        const p = page(pathname);
        await p.app.api.post({ op: 'get_state' });
        assert.deepStrictEqual(p.asked, ['http://127.0.0.1:1' + folder], pathname);
    }
    for (const file of ['debugger.html', 'debugger.css']) {
        const text = fs.readFileSync(path.join(__dirname, file), 'utf8');
        assert.ok(!/(src="|href="|url\(['"]?)\//.test(text), file + ' loads a file from outside the folder');
    }
});

test('an element does only what the list of actions has', () => {
    const p = page();
    const el = { dataset: { arg: '0' }, getAttribute: () => name };
    let name = 'constructor';
    const root = { querySelectorAll: (selector) => (selector === '[data-on-click]' ? [el] : []) };
    const complaints = [];
    const error = console.error;
    console.error = (line) => complaints.push(line);
    try { p.wire(root); } finally { console.error = error; }
    assert.strictEqual(el.onclick, undefined);
    assert.strictEqual(complaints.length, 1);
    name = 'newTest';
    p.wire(root);
    assert.strictEqual(typeof el.onclick, 'function');
});

test('every action that the page names is in the list', () => {
    const p = page();
    const texts = ['debugger.html', 'debugger.js'].map((file) => fs.readFileSync(path.join(__dirname, file), 'utf8')).join('\n');
    const named = Array.from(texts.matchAll(/data-on-[a-z]+="(\w+)"/g), (m) => m[1]);
    assert.ok(named.length > 40);
    for (const name of named) assert.strictEqual(typeof p.ACTIONS[name], 'function', name);
});

(async () => {
    for (const run of waiting) await run();
    console.log('\n' + passed + ' passed, ' + failed + ' failed');
    process.exit(failed ? 1 : 0);
})();
