// Runs the loader's host-request part (`host_request_js()` in loader_js.rs) against a mock mini
// and a mock linear memory. The script comes in the variable AZ_HOST_JS_SRC. Prints
// `ok <number of checks>`; ends the process with a message when a check fails.
//
// Driven by `loader_js_host_test.rs` (`dll/tests/web_loader_host.rs`).
'use strict';

const vm = require('vm');

const src = process.env.AZ_HOST_JS_SRC;
if (!src) {
    console.error('AZ_HOST_JS_SRC is not set');
    process.exit(2);
}
vm.runInThisContext(src, { filename: 'host_request.js' });
if (typeof azMakeHostRegistry !== 'function') {
    console.error('the script defines no azMakeHostRegistry');
    process.exit(1);
}

let checks = 0;
function check(cond, what) {
    if (!cond) {
        console.error('FAIL: ' + what);
        process.exit(1);
    }
    checks++;
}

// ---- the mock page ----
const memory = { buffer: new ArrayBuffer(1 << 20) };
const UNMATCHED = 0x40158;
let heap = 0x80000;
const STATE = 42;
const answers = [];
const applied = [];
const errors = [];
let unmatchedReports = 0;
let pending = 0;
// A kind whose answer makes the "lifted" side miss an indirect dispatch.
const missKinds = new Set();

function u8() { return new Uint8Array(memory.buffer); }

const mini = {
    AzStartup_alloc(n) {
        const p = heap;
        heap += (n + 7) & ~7;
        return p;
    },
    AzStartup_free() {},
    AzStartup_answer(state, id, ptr, len, ok, outLenPtr) {
        const bytes = Buffer.from(u8().slice(ptr, ptr + len)).toString('utf8');
        answers.push({ state, id, bytes, ok, len });
        const view = new DataView(memory.buffer);
        if (missKinds.has(bytes)) {
            view.setUint32(UNMATCHED, view.getUint32(UNMATCHED, true) + 1, true);
        }
        // one SetText patch for node 1: "done"
        const text = Buffer.from('done');
        const p = this.AzStartup_alloc(9 + text.length);
        view.setUint8(p, 1);
        view.setUint32(p + 1, 1, true);
        view.setUint32(p + 5, text.length, true);
        u8().set(text, p + 9);
        view.setUint32(outLenPtr, 9 + text.length, true);
        return p;
    },
    AzStartup_getRequestStatus() { return 1; },
};

const host = azMakeHostRegistry({
    mini: () => mini,
    state: () => STATE,
    memory: () => memory,
    applyPatches: (ptr, len) => applied.push({ ptr, len }),
    reportUnmatched: () => { unmatchedReports++; },
    pending: (d) => { pending += d; },
});

// What lifted code does: write kind \0 args into memory and call the import with i64s.
let nextId = 100n;
function post(kind, args) {
    const msg = Buffer.concat([Buffer.from(kind, 'latin1'), Buffer.from([0]), Buffer.from(args)]);
    const ptr = mini.AzStartup_alloc(msg.length);
    u8().set(msg, ptr);
    const id = nextId++;
    host.request(id, BigInt(ptr), BigInt(msg.length));
    // the Vec is dropped when the lifted caller returns: the registry must have copied it
    u8().fill(0xEE, ptr, ptr + msg.length);
    return id;
}

const settle = () => new Promise((r) => setTimeout(r, 0));

const realError = console.error;
const realWarn = console.warn;
console.error = (...a) => { errors.push(a.join(' ')); };
console.warn = () => {};

(async () => {
    // echo: called with the args, answered with them, ok = 1, never inside the request
    const echoId = post('echo', 'hello');
    check(answers.length === 0, 'the answer is not re-entrant');
    check(pending === 1, 'a request in flight is pending work');
    await settle();
    check(answers.length === 1, 'echo answered once');
    check(answers[0].id === echoId && typeof answers[0].id === 'bigint', 'the id goes back as the BigInt it came as');
    check(answers[0].state === STATE, 'the state pointer');
    check(answers[0].bytes === 'hello', 'echo answers its args: ' + answers[0].bytes);
    check(answers[0].ok === 1, 'echo answers ok = 1');
    check(applied.length === 1 && applied[0].len === 13, 'the patches are applied like a dispatch');
    check(pending === 0, 'nothing pending after the answer');

    // a missing handler answers ok = 0, with no bytes
    const missingId = post('nope.kind', 'x');
    await settle();
    check(answers.length === 2 && answers[1].id === missingId, 'a missing handler is answered');
    check(answers[1].ok === 0 && answers[1].len === 0, 'a missing handler answers ok = 0');

    // a registered handler gets its args and kind, and may answer a string
    let seen = null;
    host.register('upper', async (args, kind) => {
        seen = { args: Buffer.from(args).toString(), kind, isBytes: args instanceof Uint8Array };
        return Buffer.from(args).toString().toUpperCase();
    });
    post('upper', 'abc');
    await settle();
    check(seen && seen.args === 'abc' && seen.kind === 'upper' && seen.isBytes, 'the handler gets the args as bytes');
    check(answers[2].bytes === 'ABC' && answers[2].ok === 1, 'a string answer is UTF-8');

    // a rejected promise and a throwing handler answer ok = 0
    host.register('fails', async () => { throw new Error('no'); });
    host.register('throws', () => { throw new Error('no'); });
    post('fails', '');
    post('throws', '');
    await settle();
    check(answers[3].ok === 0 && answers[4].ok === 0, 'a failed handler answers ok = 0');

    // an unmatched dispatch during the answer is reported loudly
    missKinds.add('miss');
    post('echo', 'miss');
    await settle();
    check(unmatchedReports === 1, 'the unmatched dispatch is reported');
    check(errors.some((e) => e.indexOf('AZ_RESUME_CALLBACKS') !== -1), 'and named as a missing resume target');

    // the registration rejects nonsense
    let threw = false;
    try { host.register('', () => {}); } catch (e) { threw = true; }
    check(threw, 'an empty kind is refused');
    check(pending === 0, 'every request settled');

    console.error = realError;
    console.warn = realWarn;
    console.log('ok ' + checks);
})().catch((e) => {
    console.error = realError;
    console.error('FAIL: ' + (e && e.stack || e));
    process.exit(1);
});
