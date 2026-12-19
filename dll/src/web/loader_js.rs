//! Generates the `azul-loader.js` WASM bootstrap script.
//!
//! Instantiates `azul-mini.wasm` and per-callback WASMs (`/az/cb/<sym>.<hash>.wasm`) into a
//! shared `WebAssembly.Table` (`funcref`), registers DOM listeners on `document.body`, marshals
//! events into a 256-byte buffer for `AzStartup_dispatchEvent`, and applies the returned patch
//! byte-stream.
//!
//! Client-side only (no `POST /az/exec/` server fallback); failures log to console and no-op.

/// Generates the loader JavaScript using `<link rel="preload">` for `mini.wasm` and
/// `[data-az-wasm]` attributes for per-callback WASMs.
pub fn generate_loader_js() -> String {
    generate_m8_loader()
}

/// The line of the loader that [`HOST_REQUEST_JS`] replaces.
const HOST_REQUEST_JS_MARKER: &str = "// @@AZ_HOST_REQUEST_JS@@";

/// The host-request part of the loader (B3 R3), on its own so a test can run it under node
/// against a mock `azMini` (`loader_js_host_test.rs`).
#[must_use]
pub fn host_request_js() -> &'static str {
    HOST_REQUEST_JS
}

/// Requests the host answers. Lifted code hands a request over through the import
/// `__az_host_request(id: i64, msg_ptr: i64, msg_len: i64)` (the bridge of `__az_host_post`); the
/// registry runs the kind's handler later and answers through `AzStartup_answer`.
///
/// `azMakeHostRegistry(env)` takes what it needs as functions: `mini()`, `state()`, `memory()`,
/// `applyPatches(ptr, len)`, and optionally `reportUnmatched()` and `pending(delta)`.
const HOST_REQUEST_JS: &str = r#"// =====================================================================
// B3 R3: requests the host answers. Lifted code hands a request over
// through the import `__az_host_request(id, msg_ptr, msg_len)` (all i64,
// BigInt here): msg is the kind (ASCII), a 0 byte, then the args. The
// handler registered for the kind runs LATER - on a microtask, never
// inside the lifted caller - as `async (args: Uint8Array, kind) ->
// Uint8Array | string | ArrayBuffer`. When it settles, the answer is
// written into linear memory and handed to mini's
// AzStartup_answer(state, id, ptr, len, ok, outLenPtr); its patches are
// applied like a dispatch's. A missing handler or a rejected promise
// answers ok=0: the API then reports "not available" or "failed" in its
// own result, it never hangs.
// =====================================================================
// Must match REQUEST_STATUS_* in dll/src/web/eventloop.rs.
var AZ_REQUEST_STATUS_ANSWERED    = 1;
var AZ_REQUEST_STATUS_PUMP_FAILED = 2;
var AZ_REQUEST_STATUS_NO_ENTRIES  = 4;
// The unmatched-indirect-dispatch counter of the lifted dispatchers
// (see azUnmatchedDispatches).
var AZ_UNMATCHED_DISPATCH_COUNT = 0x40158;

function azMakeHostRegistry(env) {
    var handlers = Object.create(null);
    // Built in: answers its args. Tests and the e2e scenario use it.
    handlers['echo'] = function(args) { return args; };
    var later = (typeof queueMicrotask === 'function')
        ? queueMicrotask
        : function(f) { Promise.resolve().then(f); };
    var empty = new Uint8Array(0);

    function register(kind, fn) {
        if (typeof kind !== 'string' || kind.length === 0 || typeof fn !== 'function') {
            throw new TypeError('azRegisterHostHandler(kind: string, fn: async (args: Uint8Array, kind) => bytes)');
        }
        handlers[kind] = fn;
    }

    function toBytes(v) {
        if (v instanceof Uint8Array) return v;
        if (typeof v === 'string') return new TextEncoder().encode(v);
        if (v instanceof ArrayBuffer) return new Uint8Array(v);
        if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
        if (v === undefined || v === null) return empty;
        return new TextEncoder().encode(JSON.stringify(v));
    }

    function unmatched() {
        var m = env.memory();
        if (!m || m.buffer.byteLength < AZ_UNMATCHED_DISPATCH_COUNT + 4) return 0;
        return new DataView(m.buffer).getUint32(AZ_UNMATCHED_DISPATCH_COUNT, true);
    }

    function pending(delta) {
        if (typeof env.pending === 'function') env.pending(delta);
    }

    // Hands the answer to mini and applies what the resumes changed.
    function answer(id, bytes, ok) {
        var mini = env.mini();
        var memory = env.memory();
        if (!mini || typeof mini.AzStartup_answer !== 'function' || !memory) {
            console.error('[azul-web] host answer for request ' + id +
                          ' dropped: mini has no AzStartup_answer');
            return;
        }
        var len = bytes.length;
        var ptr = 0;
        if (len > 0) {
            ptr = mini.AzStartup_alloc(len) >>> 0;
            if (!ptr) {
                console.error('[azul-web] host answer: alloc(' + len + ') failed; answering ok=0');
                len = 0;
                ok = 0;
            } else {
                new Uint8Array(memory.buffer, ptr, len).set(bytes);
            }
        }
        var outLenPtr = mini.AzStartup_alloc(4) >>> 0;
        if (!outLenPtr) {
            console.error('[azul-web] host answer: alloc(4) failed; request ' + id + ' stays open');
            if (ptr) mini.AzStartup_free(ptr, len);
            return;
        }
        new DataView(memory.buffer).setUint32(outLenPtr, 0, true);
        var missesBefore = unmatched();
        var patchesPtr = 0;
        try {
            patchesPtr = mini.AzStartup_answer(
                env.state(), typeof id === 'bigint' ? id : BigInt(id), ptr, len, ok ? 1 : 0, outLenPtr
            ) >>> 0;
        } catch (e) {
            console.error('[azul-web] AzStartup_answer TRAPPED for request ' + id + ':',
                          (e && (e.stack || e.message)) || e);
        }
        // a fresh view: the answer may have grown the memory
        var view = new DataView(memory.buffer);
        var patchesLen = view.getUint32(outLenPtr, true);
        // The same recovery as azDispatch: the SetText TLV describes itself
        // when the lifted out_len store is lost.
        if (patchesLen === 0 && patchesPtr) {
            var pl0 = view.getUint32(patchesPtr + 5, true);
            if (pl0 > 0 && pl0 < 64) patchesLen = 9 + pl0;
        }
        if (patchesPtr && patchesLen) env.applyPatches(patchesPtr, patchesLen);
        var status = (typeof mini.AzStartup_getRequestStatus === 'function')
            ? (mini.AzStartup_getRequestStatus(env.state()) >>> 0) : 0;
        if (status & AZ_REQUEST_STATUS_NO_ENTRIES) {
            console.error('[azul-web] request ' + id + ' answered, but the page loaded no ' +
                          'request entries (AzRequest_hostAnswer / AzRequest_pump)');
        }
        if ((status & AZ_REQUEST_STATUS_PUMP_FAILED) || unmatched() !== missesBefore) {
            console.error('[azul-web] request ' + id + ': a decoder or a resume callback ' +
                          'is not among the lifted request entries\' indirect targets ' +
                          '(name it in AZ_RESUME_CALLBACKS)');
            if (typeof env.reportUnmatched === 'function') env.reportUnmatched();
        }
        mini.AzStartup_free(outLenPtr, 4);
        if (ptr) mini.AzStartup_free(ptr, len);
    }

    // The import `__az_host_request`: copies the message at once (it is a
    // Vec the lifted caller drops when it returns) and answers later.
    function request(id, msgPtr, msgLen) {
        var msg;
        try {
            msg = new Uint8Array(env.memory().buffer, Number(msgPtr), Number(msgLen)).slice();
        } catch (e) {
            console.error('[azul-web] host request ' + id + ': message out of bounds:',
                          e && e.message);
            pending(1);
            later(function() {
                try { answer(id, empty, 0); } finally { pending(-1); }
            });
            return;
        }
        var zero = msg.indexOf(0);
        var kindBytes = zero < 0 ? msg : msg.subarray(0, zero);
        var args = zero < 0 ? empty : msg.slice(zero + 1);
        var kind = '';
        for (var i = 0; i < kindBytes.length; i++) kind += String.fromCharCode(kindBytes[i]);
        var handler = Object.prototype.hasOwnProperty.call(handlers, kind) ? handlers[kind] : null;
        pending(1);
        if (typeof handler !== 'function') {
            console.warn('[azul-web] no host handler for "' + kind + '" (request ' + id +
                         '): answering ok=0');
            later(function() {
                try { answer(id, empty, 0); } finally { pending(-1); }
            });
            return;
        }
        later(function() {
            var settled;
            try {
                settled = Promise.resolve(handler(args, kind));
            } catch (e) {
                settled = Promise.reject(e);
            }
            settled.then(
                function(v) { answer(id, toBytes(v), 1); },
                function(e) {
                    console.warn('[azul-web] host handler "' + kind + '" failed (request ' +
                                 id + '):', (e && (e.message || e)) || e);
                    answer(id, empty, 0);
                }
            ).then(
                function() { pending(-1); },
                function(e) {
                    pending(-1);
                    console.error('[azul-web] host answer for request ' + id + ' failed:', e);
                }
            );
        });
    }

    return { handlers: handlers, register: register, request: request, answer: answer };
}
"#;

/// Builds the bootstrap loader script.
fn generate_m8_loader() -> String {
    M8_LOADER_JS.replace(HOST_REQUEST_JS_MARKER, HOST_REQUEST_JS)
}

/// The loader with [`HOST_REQUEST_JS_MARKER`] where [`HOST_REQUEST_JS`] goes.
const M8_LOADER_JS: &str = r#"(function(){
'use strict';

// =====================================================================
// Settle protocol (scripts/web-e2e-harness-plan.md): the browser has no
// frame-complete signal, so harnesses poll `window.__az_pending` — a
// count of in-flight async work (bootstrap, wasm/font fetches,
// navigation). "Settled" = __az_pending === 0 sustained across two
// requestAnimationFrame ticks; `window.__az_settled(cb)` encapsulates
// that wait. Dispatches are synchronous and never touch the counter.
// =====================================================================
window.__az_pending = (window.__az_pending || 0) + 1; // this script's own bootstrap
window.__az_settled = function(cb) {
    function check() {
        if (window.__az_pending === 0) {
            requestAnimationFrame(function() {
                if (window.__az_pending === 0) {
                    requestAnimationFrame(function() {
                        if (window.__az_pending === 0) cb();
                        else check();
                    });
                } else check();
            });
        } else setTimeout(check, 16);
    }
    check();
};

// =====================================================================
// Event-kind constants — must match `event_kind` module in
// dll/src/web/eventloop.rs.
// =====================================================================
var EVT_CLICK     = 0;
var EVT_MOUSEDOWN = 1;
var EVT_MOUSEUP   = 2;
var EVT_MOUSEMOVE = 3;
var EVT_DBLCLICK  = 4;
var EVT_WHEEL     = 5;
var EVT_KEYDOWN   = 6;
var EVT_KEYUP     = 7;
var EVT_FOCUSIN   = 8;
var EVT_FOCUSOUT  = 9;
var EVT_RESIZE    = 10;
var EVT_SCROLL    = 11;
// S1 : non-bubbling target events + right-click.
var EVT_MOUSEENTER  = 12;
var EVT_MOUSELEAVE  = 13;
var EVT_CONTEXTMENU = 14;
// G2-a-i: azul's MouseOver is the ENTRY event since the MouseOver/MouseMove
// split, so it needs a kind of its own — decoding it as EVT_MOUSEMOVE made
// the two filters register the same kind and left MouseOver firing on every
// move. Must match `event_kind::MOUSEOVER` in dll/src/web/eventloop.rs.
var EVT_MOUSEOVER = 15;
// 9d-i-a: the pointer-lock pair. RAWMOUSEMOTION carries movementX/Y as 24.8
// fixed-point i32 in the X/Y slots and the pointerId in BUTTON_OR_KEY;
// POINTERLOCKCHANGE carries 1 (held) / 0 (released) in BUTTON_OR_KEY. Both
// are window-scoped broadcasts. Must match `event_kind` in eventloop.rs.
var EVT_RAWMOUSEMOTION    = 16;
var EVT_POINTERLOCKCHANGE = 17;

// 10e-i / 9d-i-a: sub-pixel coordinates travel as 24.8 fixed point
// (`Math.round(v * 256)`), never as f32 bits - `f32::from_bits` proved
// unreliable through the lift. Capacities match `pointer_samples` in
// eventloop.rs: 24 + 8 + 8 * (24 + 4) = 256, the whole event buffer.
var AZ_FP_SCALE = 256;
var AZ_MAX_COALESCED = 24;
var AZ_MAX_PREDICTED = 4;

var EVENT_BUFFER_SIZE = 256;
var OUT_LEN_SIZE = 4;
var SENTINEL_NO_NODE = 0xFFFFFFFF;

// =====================================================================
// Shared state (populated by azBootstrap).
// =====================================================================
var azMini = null;       // mini.wasm instance.exports
var azState = 0;          // App state ptr from AzStartup_init
var azMemory = null;      // mini's WebAssembly.Memory (shared via export)
var azTable = null;       // WebAssembly.Table for indirect callback dispatch

// __multi3 = compiler-rt 128-bit multiply, a LEAKED wasm import (same class as the
// fmaxf/fminf/roundf libcall leak). LLVM lowers Rust u128/i128 multiply (Vec/Layout::array
// overflow checks, ratio math) to a `__multi3` call. Unprovided it stubs to 0/garbage AND
// never writes its sret → corrupt alloc sizes/lengths. Real impl: result(128) → [sret].
// wasm sig (i32 sret, i64 aLo, i64 aHi, i64 bLo, i64 bHi) -> nil.
function azMulti3(sret, aLo, aHi, bLo, bHi) {
    var dv = new DataView(azMemory.buffer);
    var mask = 0xFFFFFFFFFFFFFFFFn;
    var a = ((BigInt.asUintN(64, BigInt(aHi))) << 64n) | BigInt.asUintN(64, BigInt(aLo));
    var b = ((BigInt.asUintN(64, BigInt(bHi))) << 64n) | BigInt.asUintN(64, BigInt(bLo));
    var p = BigInt.asUintN(128, a * b);
    dv.setBigUint64(Number(sret), p & mask, true);
    dv.setBigUint64(Number(sret) + 8, (p >> 64n) & mask, true);
}

// libc memset/memcpy/memmove — LEAKED wasm imports, same class as __multi3.
// The LLVM wasm backend lowers the lifted `@llvm.memset`/`@llvm.memmove`
// (BumpAlloc zero-init, the LibcMemcpy/LibcMemset stub bodies, every large /
// non-constant-size struct or Vec move) to a CALL to `env.memcpy`/`memset`/
// `memmove` when bulk-memory is off (the cb/layout/mini wasms import them —
// see the wasm import section: env.memset/memmove/memcpy). UNPROVIDED they
// fall through to the Proxy's i32_noop → every such copy/fill is a NO-OP →
// freshly-allocated memory stays garbage (e.g. a Vec::clone's memcpy'd dest,
// hashbrown ctrl bytes, Box::new struct moves) → the consumer derefs garbage
// → `memory access out of bounds` (the browser text-shaping/Css::from OOB,
// root-caused — the Node harness worked ONLY because it supplied real
// impls). C ABI: all three return `dest`. `copyWithin` is overlap-safe, so it
// is correct for memcpy AND memmove. A fresh Uint8Array per call avoids a
// detached-buffer hazard after `memory.grow`.
function azMemset(d, c, n) { new Uint8Array(azMemory.buffer).fill(c & 0xFF, d, d + n); return d; }
function azMemcpy(d, s, n) { new Uint8Array(azMemory.buffer).copyWithin(d, s, s + n); return d; }

// __udivti3 = compiler-rt 128-bit UNSIGNED divide (a / b), same LEAKED-import
// class + sret shape (sig=5) as __multi3. mini.wasm calls it at 46 sites
// (ratio/proportion math, hashing). UNPROVIDED → Proxy i32_noop → every i128
// divide returns 0 → garbage quotients. Result returned via the sret pointer.
function azUdivti3(sret, aLo, aHi, bLo, bHi) {
    var dv = new DataView(azMemory.buffer);
    var mask = 0xFFFFFFFFFFFFFFFFn;
    var a = ((BigInt.asUintN(64, BigInt(aHi))) << 64n) | BigInt.asUintN(64, BigInt(aLo));
    var b = ((BigInt.asUintN(64, BigInt(bHi))) << 64n) | BigInt.asUintN(64, BigInt(bLo));
    var q = b === 0n ? 0n : (a / b);
    dv.setBigUint64(Number(sret), q & mask, true);
    dv.setBigUint64(Number(sret) + 8, (q >> 64n) & mask, true);
}

// remill memory/atomic intrinsics. EVERY lifted wasm (mini AND the per-cb /
// per-layout ones) imports these; the generic `stubFor` Proxy below is WRONG for
// them in two ways:
//   1. correctness — reads return 0, writes are DROPPED, and CAS never succeeds
//      (a CAS-retry loop would spin forever);
//   2. TYPE — `stubFor` returns `0n` for any name matching /_64\b/, but
//      `__remill_compare_exchange_memory_64` is `(i32,i64,i32,i64) -> i32` (it
//      returns the Memory TOKEN, not a value). Handing wasm a BigInt where i32 is
//      declared throws `TypeError: Cannot convert a BigInt value to a number` at
//      the JS→wasm boundary, which aborted azBootstrap before the click listeners
// were installed.
// `mem` is remill's opaque Memory token: return it unchanged to keep the
// memory-ordering chain intact. Addresses are guest = wasm linear offsets.
// (The Node harness always supplied these to BOTH its mini and cb envs — which is
// exactly why the Node harness passed while the browser did not.)
function azRemillIntrinsics() {
    return {
        __remill_read_memory_8:  function(mem, a) { return new DataView(azMemory.buffer).getUint8(Number(a)); },
        __remill_read_memory_16: function(mem, a) { return new DataView(azMemory.buffer).getUint16(Number(a), true); },
        __remill_read_memory_32: function(mem, a) { return new DataView(azMemory.buffer).getUint32(Number(a), true); },
        __remill_read_memory_64: function(mem, a) { return new DataView(azMemory.buffer).getBigUint64(Number(a), true); },
        __remill_write_memory_8:  function(mem, a, v) { new DataView(azMemory.buffer).setUint8(Number(a), Number(v) & 0xFF); return mem; },
        __remill_write_memory_16: function(mem, a, v) { new DataView(azMemory.buffer).setUint16(Number(a), Number(v) & 0xFFFF, true); return mem; },
        __remill_write_memory_32: function(mem, a, v) { new DataView(azMemory.buffer).setUint32(Number(a), Number(v) >>> 0, true); return mem; },
        __remill_write_memory_64: function(mem, a, v) { new DataView(azMemory.buffer).setBigUint64(Number(a), BigInt.asUintN(64, BigInt(v)), true); return mem; },
        __remill_atomic_begin: function(mem) { return mem; },
        __remill_atomic_end:   function(mem) { return mem; },
        __remill_compare_exchange_memory_8: function(mem, addr, expPtr, desired) {
            var u8 = new Uint8Array(azMemory.buffer), a = Number(addr), e = Number(expPtr);
            var actual = u8[a];
            if (actual === u8[e]) { u8[a] = Number(desired) & 0xFF; }
            u8[e] = actual;
            return mem;
        },
        __remill_compare_exchange_memory_32: function(mem, addr, expPtr, desired) {
            var dv = new DataView(azMemory.buffer), a = Number(addr), e = Number(expPtr);
            var actual = dv.getUint32(a, true);
            if (actual === dv.getUint32(e, true)) { dv.setUint32(a, Number(desired) >>> 0, true); }
            dv.setUint32(e, actual, true);
            return mem;
        },
        __remill_compare_exchange_memory_64: function(mem, addr, expPtr, desired) {
            var dv = new DataView(azMemory.buffer), a = Number(addr), e = Number(expPtr);
            var actual = dv.getBigUint64(a, true);
            if (actual === dv.getBigUint64(e, true)) { dv.setBigUint64(a, BigInt.asUintN(64, BigInt(desired)), true); }
            dv.setBigUint64(e, actual, true);
            return mem;
        },
    };
}

// node_idx → table_idx (M8.6 stub: identity since dispatchEvent uses
// node_idx as the fn-addr-lookup key. M8.5c+ will swap to real
// fn-addrs harvested from a hydrated StyledDom.)
var azFnAddrToTableIdx = new Map();

// M10-D: parsed manifest + boundary symbol table. In sharded mode,
// every Az* framework symbol referenced by a cb / layout / mini wasm
// becomes an env-import named `sub_<canonical_synth_hex>`. The
// boundary shard at `/az/fn/<name>.<hash>.wasm` exports the matching
// `sub_<canonical_synth_hex>` body. Once loaded, the export goes
// into azBoundarySymbols and azCallbackImports() routes env-imports
// through it before falling back to stub-noops.
var azManifest = null;
var azBoundarySymbols = new Map();   // sub_<synth_hex> → exported wasm fn

// @@AZ_HOST_REQUEST_JS@@

// The page's host: `__az_host_request` of every lifted module goes here, and
// `window.azRegisterHostHandler(kind, async (args, kind) => bytes)` adds a
// handler (the passkey handler is a later task; `echo` is built in).
var azHost = azMakeHostRegistry({
    mini: function() { return azMini; },
    state: function() { return azState; },
    memory: function() { return azMemory; },
    applyPatches: function(ptr, len) { azApplyPatches(ptr, len); },
    reportUnmatched: function() { azUnmatchedDispatches(); },
    // Settle protocol: a host request in flight is async work.
    pending: function(delta) { window.__az_pending += delta; },
});
if (typeof window !== 'undefined') {
    window.azRegisterHostHandler = azHost.register;
}

// B3 R4: table slots of the lifted request entries (0 = not loaded), handed
// to mini with AzStartup_setRequestEntries after AzStartup_init.
var azRequestAnswerTableIdx = 0;
var azRequestPumpTableIdx = 0;

// =====================================================================
// Imports given to mini.wasm at instantiate-time.
// `__indirect_function_table` + `__az_resolve_callback` are the
// load-bearing ones; everything else (remill FPU helpers, lift
// dedup artifacts like `sub_<hex>.1`) falls through to a Proxy
// that returns shape-appropriate no-ops. Without the Proxy, any
// new import added by a future eventloop lift fails instantiation.
// =====================================================================
function azMakeMiniImports() {
    azTable = new WebAssembly.Table({ initial: 64, element: 'anyfunc' });
    var i64_noop  = function() { return 0n; };
    var i32_noop  = function() { return 0; };
    var void_noop = function() { /* no return */ };
    var realEnv = {
        __indirect_function_table: azTable,
        __az_resolve_callback: function(fnAddr) {
            var n = Number(fnAddr);
            var idx = azFnAddrToTableIdx.get(n);
            return idx === undefined ? SENTINEL_NO_NODE : idx;
        },
        // M12.7: libc math libcalls. LLVM's wasm backend lowers Rust f32::max/min
        // (`@llvm.maxnum/minnum.f32`) and .round() to `fmaxf`/`fminf`/`roundf` calls
        // (their NaN/sign-of-zero semantics differ from wasm's native f32.max/min).
        // These MUST be real — the layout solver floors every used size with
        // `.max(0.0)`, so a 0-returning stub zeroes ALL widths/heights. fmaxf/fminf
        // follow IEEE maxNum/minNum (a NaN operand yields the other).
        fmaxf: function(a, b) { return a !== a ? b : (b !== b ? a : Math.max(a, b)); },
        fminf: function(a, b) { return a !== a ? b : (b !== b ? a : Math.min(a, b)); },
        fmax:  function(a, b) { return a !== a ? b : (b !== b ? a : Math.max(a, b)); },
        fmin:  function(a, b) { return a !== a ? b : (b !== b ? a : Math.min(a, b)); },
        roundf: function(x) { return Math.sign(x) * Math.round(Math.abs(x)); },
        round:  function(x) { return Math.sign(x) * Math.round(Math.abs(x)); },
        fabsf: Math.abs, fabs: Math.abs,
        sqrtf: Math.sqrt, sqrt: Math.sqrt,
        floorf: Math.floor, floor: Math.floor,
        ceilf: Math.ceil, ceil: Math.ceil,
        truncf: Math.trunc, trunc: Math.trunc,
        powf: Math.pow, pow: Math.pow,
        __multi3: azMulti3,
        memset: azMemset, memcpy: azMemcpy, memmove: azMemcpy, __udivti3: azUdivti3,
        // B3 R3: a request leaves lifted code here (never a Proxy no-op:
        // a dropped request would wait forever).
        __az_host_request: azHost.request,
    };
    // Real remill memory/atomic intrinsics for EVERY lifted wasm (see
    // azRemillIntrinsics): the stub Proxy both corrupts memory semantics and
    // returns a BigInt where i32 is declared, which aborts bootstrap.
    Object.assign(realEnv, azRemillIntrinsics());
    function stubFor(name) {
        if (name.indexOf('write_memory') !== -1 ||
            name.indexOf('barrier') !== -1 ||
            name.indexOf('exception_clear') !== -1) return void_noop;
        if (/(?:_64|_f64)\b/.test(name)) return i64_noop;
        return i32_noop;
    }
    var handler = {
        get: function(_t, prop) {
            if (typeof prop !== 'string') return undefined;
            if (Object.prototype.hasOwnProperty.call(realEnv, prop)) {
                return realEnv[prop];
            }
            return stubFor(prop);
        },
        has: function() { return true; },
    };
    return { env: new Proxy({}, handler) };
}

// =====================================================================
// Per-callback / per-layout WASM imports.
//
// Per-cb wasms are linked with `--import-memory` + `--import-table`
// so they share linear address space + the indirect funcref table
// with mini.wasm. JS routes `env.memory` to mini's exported memory
// + `env.__indirect_function_table` to the table created in
// azMakeMiniImports.
//
// `--allow-undefined` means any other unresolved symbol becomes an
// import too — for the lifted remill code that's
// `__remill_fpu_exception_clear/test` (FP exception helpers) plus
// any `sub_<hex>` the recursive walk left as a stub. We satisfy
// them all with a Proxy that returns shape-appropriate no-ops:
// 0n for *_64 (i64), undefined for void-shaped helpers, 0 for the
// rest (i32). Surfacing as a Proxy means new mangled imports
// added by future lift work don't need a per-name JS shim.
// =====================================================================
function azCallbackImports() {
    var i64_noop  = function() { return 0n; };
    var i32_noop  = function() { return 0; };
    var void_noop = function() { /* no return */ };
    function stubFor(name) {
        if (name.indexOf('write_memory') !== -1 ||
            name.indexOf('barrier') !== -1 ||
            name.indexOf('exception_clear') !== -1) return void_noop;
        if (/_64\b/.test(name)) return i64_noop;
        return i32_noop;
    }
    // Real bindings: shared memory + shared table. Everything else
    // falls through to the Proxy.
    var realEnv = {
        memory: azMemory,
        __indirect_function_table: azTable,
        __multi3: azMulti3,
        memset: azMemset, memcpy: azMemcpy, memmove: azMemcpy, __udivti3: azUdivti3,
        // B3 R3: the request of an app callback, a resume or the pump.
        __az_host_request: azHost.request,
    };
    // Real remill memory/atomic intrinsics for EVERY lifted wasm (see
    // azRemillIntrinsics): the stub Proxy both corrupts memory semantics and
    // returns a BigInt where i32 is declared, which aborts bootstrap.
    Object.assign(realEnv, azRemillIntrinsics());
    var handler = {
        get: function(_target, prop) {
            if (typeof prop !== 'string') return undefined;
            if (Object.prototype.hasOwnProperty.call(realEnv, prop)) {
                return realEnv[prop];
            }
            // M10-D: route every `sub_<canonical_synth_hex>` env-import
            // through the boundary symbol table. In sharded mode the
            // boundary shard exports the matching body; in legacy
            // mode the map is empty and we drop to stub-noop, which
            // matches the pre-M10-D behavior (the cb's wasm bundles
            // the body so the env-import was never reached).
            if (azBoundarySymbols.has(prop)) {
                return azBoundarySymbols.get(prop);
            }
            return stubFor(prop);
        },
        has: function() { return true; },
    };
    return { env: new Proxy({}, handler) };
}

// M10-D: fetch the manifest (best-effort) + pre-load every boundary
// shard. Each shard's `sub_<canonical_synth_hex>` export gets routed
// into `azBoundarySymbols` so subsequent cb / layout instantiations
// (which import `env.sub_<canonical_synth_hex>`) resolve to the real
// boundary body instead of a stub-noop.
//
// Skips silently when the manifest endpoint returns 404 / non-JSON
// (legacy bundled mode = sharded build off; per-cb wasms ship every
// boundary body inline, no shards needed). Errors loading individual
// shards downgrade to "stub-noop for that boundary" so a single
// missing shard doesn't break the whole page.
async function azLoadBoundaryShards() {
    try {
        var resp = await fetch('/az/manifest.json');
        if (!resp.ok) {
            console.debug('[azul-web] no manifest available (legacy mode)');
            return;
        }
        azManifest = await resp.json();
    } catch (e) {
        console.debug('[azul-web] manifest fetch failed:', e);
        return;
    }
    if (!azManifest || !Array.isArray(azManifest.boundaries) ||
        azManifest.boundaries.length === 0) {
        console.debug('[azul-web] manifest has no boundary shards (legacy mode)');
        return;
    }
    console.info('[azul-web] loading ' + azManifest.boundaries.length +
                 ' boundary shards...');
    // Parallel-fetch every shard. Each shard's wasm imports
    // env.memory + env.__indirect_function_table (same wiring as
    // cb wasms) but exports `sub_<canonical_synth_hex>` (the raw
    // remill-shape body) for downstream wasms to import.
    var imports = azCallbackImports();
    var loads = azManifest.boundaries.map(async function(b) {
        try {
            var mod = await WebAssembly.instantiateStreaming(fetch(b.url), imports);
            var bodyFn = mod.instance.exports[b.body_export];
            if (typeof bodyFn !== 'function') {
                console.warn('[azul-web] boundary ' + b.name + ' missing export ' +
                             b.body_export);
                return;
            }
            azBoundarySymbols.set(b.body_export, bodyFn);
            console.debug('[azul-web] boundary loaded: ' + b.name + ' → ' +
                          b.body_export);
        } catch (e) {
            console.warn('[azul-web] boundary load failed for ' + b.name + ':', e);
        }
    });
    await Promise.all(loads);
    console.info('[azul-web] boundary shards ready: ' +
                 azBoundarySymbols.size + '/' + azManifest.boundaries.length);
}

// B3 R4: instantiate the lifted request entries the manifest lists among its
// callbacks and put each into a table slot of its own. A failed lift (no-op
// module, client_side=false) is left out: its export has another type, and
// mini's call_indirect would trap on it.
async function azLoadRequestEntries() {
    var list = (azManifest && Array.isArray(azManifest.callbacks)) ? azManifest.callbacks : [];
    for (var i = 0; i < list.length; i++) {
        var entry = list[i];
        if (entry.name !== 'AzRequest_hostAnswer' && entry.name !== 'AzRequest_pump') continue;
        if (!entry.client_side) {
            console.warn('[azul-web] request entry ' + entry.name +
                         ' did not lift: host requests are not answered on this page');
            continue;
        }
        try {
            var mod = await WebAssembly.instantiateStreaming(fetch(entry.url), azCallbackImports());
            var fn = mod.instance.exports.callback;
            if (typeof fn !== 'function') {
                console.warn('[azul-web] ' + entry.url + ' has no `callback` export');
                continue;
            }
            var idx = azTable.length;
            azTable.grow(1);
            azTable.set(idx, fn);
            if (entry.name === 'AzRequest_hostAnswer') {
                azRequestAnswerTableIdx = idx;
            } else {
                azRequestPumpTableIdx = idx;
            }
            console.debug('[azul-web] request entry ' + entry.name + ' → table[' + idx + ']');
        } catch (e) {
            console.warn('[azul-web] failed to instantiate ' + entry.url + ':', e);
        }
    }
}

// =====================================================================
// M8.7c-3 hydration state — wasm-side AzRefAny constructed at boot.
// =====================================================================
var azRefAnyPtr = 0;    // wasm offset of the 24B AzRefAny aggregate
var azModelPtr  = 0;    // wasm offset of the user-data struct
                          // (hello-world: 4B holding the u32 counter)
// M9-2: Layout-cb instance + reserved table slot. The layout cb's
// `callback` export has the M9-1 wrapper shape
// `(refany_lo: i64, refany_hi: i64, info_ptr: i32, out_ptr: i32) -> i32`
// — last arg is the caller-allocated destination buffer for the
// returned AzDom (X8 hidden-ptr return). M9-3 wires the actual
// invocation via __az_call_indirect inside AzStartup_initLayoutCache.
var azLayoutCb = null;
var azLayoutCbTableIdx = -1;

// =====================================================================
// Bootstrap.
// =====================================================================
async function azBootstrap() {
    var miniLink = document.querySelector('link[rel="preload"][href*="/az/mini."]');
    if (!miniLink) {
        console.error('[azul-web] no /az/mini.<hash>.wasm preload hint found');
        return;
    }
    var miniUrl = miniLink.getAttribute('href');

    // 1. Fetch + instantiate mini.wasm with shared table + JS-side
    //    __az_resolve_callback. Mini OWNS the shared memory so it
    //    must instantiate before any wasm that imports memory.
    var imports = azMakeMiniImports();
    try {
        var miniMod = await WebAssembly.instantiateStreaming(fetch(miniUrl), imports);
        azMini = miniMod.instance.exports;
    } catch (e) {
        console.error('[azul-web] failed to instantiate mini.wasm:', e);
        return;
    }
    azMemory = azMini.memory;
    console.debug('[azul-web] mini exports:', Object.keys(azMini));

    // 1.5. M10-D: load every boundary shard (api.json Framework
    //      symbols factored out of the cb / layout / mini bundles).
    //      Their `sub_<canonical_synth_hex>` exports populate
    //      azBoundarySymbols so subsequent cb / layout instantiations
    //      can route their env-imports through them. Skips silently
    //      in legacy bundled mode (no manifest endpoint or empty
    //      boundaries array).
    await azLoadBoundaryShards();

    // 2./3. ( BOOTSTRAP-ORDER FIX) init + hydrate MOVED BELOW the cb/layout wasm
    //    instantiations. Every module instantiation re-runs its DATA SEGMENTS over the
    //    shared memory; the layout wasm carries the multi-MiB lifted-data mirror whose
    //    segments span the same band the bump heap allocates from (0x110000..~0x8664000 ∋
    //    0x6000000). Init/hydrate before it → EventloopState/RefAny/model bytes are
    //    CLOBBERED by the mirror → the cb's type_id check fails → every click = DoNothing.
    //    (Same ordering the node harness has always used.)

    // 4. Discover + instantiate per-callback WASMs. Each gets put at
    //    table[node_idx] AND recorded in azNodeCbFns so the
    //    direct-invoke click handler below can call them without
    //    going through AzStartup_dispatchEvent.
    var cbs = document.querySelectorAll('[data-az-cb][data-az-wasm]');
    var azCbNodeIdxs = [];
    for (var i = 0; i < cbs.length; i++) {
        var el = cbs[i];
        var nodeIdxStr = el.getAttribute('data-az-cb');
        var nodeIdx = parseInt(nodeIdxStr, 10);
        if (isNaN(nodeIdx)) continue;
        var url = el.getAttribute('data-az-wasm');
        if (!url) continue;

        try {
            var cbMod = await WebAssembly.instantiateStreaming(fetch(url), azCallbackImports());
            var cbFn = cbMod.instance.exports.callback;
            if (typeof cbFn !== 'function') {
                console.warn('[azul-web] ' + url + ' has no `callback` export');
                continue;
            }
            while (azTable.length <= nodeIdx) {
                azTable.grow(16);
            }
            azTable.set(nodeIdx, cbFn);
            azFnAddrToTableIdx.set(nodeIdx, nodeIdx);
            // M9-4: remember the cb-bearing node + its registered event kind
            // (data-az-ev mirrors the callback's EventFilter); the wasm-side
            // registration happens AFTER init (azState doesn't exist yet —
            // see the bootstrap-order fix below).
            azCbNodeIdxs.push({ idx: nodeIdx, kind: azEvNameToKind(el.getAttribute('data-az-ev') || 'click') });
            console.debug('[azul-web] cb node=' + nodeIdx + ' loaded from ' + url +
                          ' → table[' + nodeIdx + ']');
        } catch (e) {
            console.warn('[azul-web] failed to instantiate ' + url + ':', e);
        }
    }

    // 4.5. M9-2/M9-3: instantiate the layout wasm + run initLayoutCache.
    //      html_render.rs emits `<link rel="preload" href="/az/layout/...">`
    //      per route; we discover it the same way we found the mini
    //      wasm. The module shares memory + table with mini via the
    //      standard azCallbackImports() wiring. Reserve a table slot,
    //      tell mini about it via AzStartup_setLayoutCbTableIdx, then
    //      drive the first layout pass via AzStartup_initLayoutCache —
    //      from there everything lives in the WASM-resident DOM (M9-4+
    //      hit-tests and diff-patches against it).
    var layoutLink = document.querySelector('link[rel="preload"][href*="/az/layout/"]');
    if (layoutLink) {
        var layoutUrl = layoutLink.getAttribute('href');
        try {
            var layoutMod = await WebAssembly.instantiateStreaming(fetch(layoutUrl), azCallbackImports());
            var cbFn = layoutMod.instance.exports.callback;
            if (typeof cbFn !== 'function') {
                console.warn('[azul-web] layout wasm has no `callback` export');
            } else {
                azLayoutCbTableIdx = azTable.length;
                azTable.grow(1);
                azTable.set(azLayoutCbTableIdx, cbFn);
                azLayoutCb = cbFn;
                console.info('[azul-web] layout cb loaded from ' + layoutUrl +
                             ' → table[' + azLayoutCbTableIdx + ']');
            }
        } catch (e) {
            console.warn('[azul-web] failed to instantiate ' + layoutUrl + ':', e);
        }
    }

    // 4.55. B3 R4: the request entries (AzRequest_hostAnswer, AzRequest_pump),
    //       listed in the manifest's callbacks. Instantiated before init like
    //       every other module (their data segments land in the shared memory).
    await azLoadRequestEntries();

    // 4.6. ( BOOTSTRAP-ORDER FIX) Every wasm is instantiated — the shared
    //      memory's data segments are final. NOW seed the bump heap (each module's
    //      segments can clobber @__az_bump_ptr's linear-memory copy), build the state,
    //      hydrate the RefAny/model, and only then run the layout pipeline.
    if (typeof azMini.AzStartup_resetBumpHeap === 'function') {
        // [] 96 MiB → 160 MiB: libazul's synth band GREW past
        // 96 MiB (the rebased dylib's __DATA tail — incl. the TLV
        // descriptor mirror at ~0x6043xxxx — now ends ~101 MiB), so a
        // 96 MiB bump base let allocations STOMP the mirrored data
        // (descriptors read as heap garbage → thread-local accesses
        // panicked). 160 MiB clears the band with ~60 MiB of headroom
        // for future dylib growth; linear memory is 512 MiB, so the
        // heap keeps ~352 MiB.
        azMini.AzStartup_resetBumpHeap(160 * 1024 * 1024);
    }
    azState = azMini.AzStartup_init(0, 0);
    if (!azState) {
        console.error('[azul-web] AzStartup_init returned 0');
        return;
    }
    console.debug('[azul-web] AzStartup_init → state ptr', azState);
    azHydrate();
    for (var ri = 0; ri < azCbNodeIdxs.length; ri++) {
        if (typeof azMini.AzStartup_registerCbNodeKind === 'function') {
            azMini.AzStartup_registerCbNodeKind(azState, azCbNodeIdxs[ri].idx, azCbNodeIdxs[ri].kind);
        } else if (typeof azMini.AzStartup_registerCbNode === 'function') {
            azMini.AzStartup_registerCbNode(azState, azCbNodeIdxs[ri].idx);
        }
    }
    if ((azRequestAnswerTableIdx || azRequestPumpTableIdx) &&
        typeof azMini.AzStartup_setRequestEntries === 'function') {
        azMini.AzStartup_setRequestEntries(azState, azRequestAnswerTableIdx, azRequestPumpTableIdx);
    }
    if (azLayoutCb) {
        if (typeof azMini.AzStartup_setLayoutCbTableIdx === 'function') {
            azMini.AzStartup_setLayoutCbTableIdx(azState, azLayoutCbTableIdx);
        }
        if (typeof azMini.AzStartup_setRefAny === 'function' && azRefAnyPtr) {
            azMini.AzStartup_setRefAny(azState, azRefAnyPtr);
        }

        // Feed the fallback font (server route /az/fallback.ttf serves the dylib's
        // embedded TTF). Without real font bytes the wasm-side solver can't shape
        // text → text nodes get no rects → bbox hit-testing can't see the button.
        if (typeof azMini.AzStartup_setFallbackFont === 'function') {
            try {
                var fontResp = await fetch('/az/fallback.ttf');
                if (fontResp.ok) {
                    var fontBytes = new Uint8Array(await fontResp.arrayBuffer());
                    var fontPtr = azMini.AzStartup_alloc(fontBytes.length);
                    new Uint8Array(azMemory.buffer).set(fontBytes, fontPtr);
                    azMini.AzStartup_setFallbackFont(fontPtr, fontBytes.length);
                    console.debug('[azul-web] fallback font registered (' + fontBytes.length + ' bytes)');
                }
            } catch (e) {
                console.warn('[azul-web] fallback font fetch failed:', e);
            }
        }

        if (typeof azMini.AzStartup_initLayoutCache === 'function') {
            var viewportW = (typeof window !== 'undefined' && window.innerWidth) || 800;
            var viewportH = (typeof window !== 'undefined' && window.innerHeight) || 600;
            var initRc = azMini.AzStartup_initLayoutCache(azState, viewportW, viewportH, 0);
            var domPtr = (typeof azMini.AzStartup_getCurrentDomPtr === 'function')
                ? azMini.AzStartup_getCurrentDomPtr(azState) : 0;
            console.info('[azul-web] initLayoutCache rc=' + initRc +
                         ' current_dom_ptr=' + domPtr);

            // M11 Sprint 1: hydrate the wasm-side StyledDom + run the layout
            // solver. Failures log but don't abort — hit-test falls back to
            // the last registered cb node when the rects cache is empty.
            // [RE-ENABLED — the func698 hydrate OOB is FIXED]
            // The trap was NOT an internal-sret field drop. Root cause: the
            // recursive-bl forwarder (transpiler_remill.rs `is_recursive_marker`)
            // passed the incoming %pc straight through to the recursive fn. But
            // `rewrite_recursive_call` rewrites a self-recursive `call rel32` to
            // rel32=0x1000_0000 (REC_MARKER) so remill won't infinite-inline it,
            // so that %pc carries +0x1000_0000. On x86 the lifted body uses %pc for
            // PC-relative DATA (switch jump tables `[%pc+disp]`), so the marker
            // accumulated +256MB per recursion level until the cascade's recursive
            // node walk (mini func698) indexed a jump table at ~768MB → OOB. Fix =
            // the forwarder now passes the constant entry pc (lift_addr), not %pc.
            // hydrate now returns rc=0 node_count=5 (Node harness) — the cascade
            // is FIXED (commit 2ba1b59de). STILL GATED on a SEPARATE, newly-reachable
            // solver bug: AzStartup_solveLayoutReal (mini func232, chain 69→68→116→232)
            // derefs a garbage pointer field — `[[State.R14]+48]+16` where the +48
            // field is garbage. Font-INDEPENDENT (layout, not text-shaping); it was
            // latent until the REC_MARKER fix let the text-shaping recursion lift at
            // all. Re-enable (drop the `false &&`) once the solver no longer traps →
            // then real geometric hit-test over solved rects. try/catch = defence.
            if (initRc === 0 && domPtr &&
                typeof azMini.AzStartup_hydrateStyledDom === 'function') {
                // A wasm trap in hydrateStyledDom MUST NOT abort bootstrap (the
                // stated policy above) — the StyledDom cascade walks the AzDom
                // the layout cb wrote via hidden-ptr/sret return, and the x86
                // internal-sret lift leaves a garbage field that the recursive
                // node walk derefs → OOB (the func698 trap). The
                // solver below was already guarded; the hydrate call was not, so
                // its trap escaped uncaught and killed the page. Catch it: the
                // click still works because azDispatch routes the button's
                // explicit data-az-cb node idx (no rects-cache hit-test needed).
                // (Proper fix = the x86 internal-sret value-flow lift — Task C1.)
                var hydrateRc = 99;
                try {
                    hydrateRc = azMini.AzStartup_hydrateStyledDom(azState);
                    var hydrated = (typeof azMini.AzStartup_isStyledDomHydrated === 'function')
                        ? azMini.AzStartup_isStyledDomHydrated(azState) : 0;
                    var nodeCount = (typeof azMini.AzStartup_getDomNodeCount === 'function')
                        ? azMini.AzStartup_getDomNodeCount(azState) : 0;
                    console.info('[azul-web] hydrateStyledDom rc=' + hydrateRc +
                                 ' hydrated=' + hydrated +
                                 ' node_count=' + nodeCount);
                } catch (e) {
                    console.error('[azul-web] hydrateStyledDom TRAPPED (non-fatal; ' +
                                  'click falls back to the registered cb node):', e && e.message);
                }
                // Prefer the REAL solver (the one the node e2e harness exercises);
                // fall back to the legacy partial solve.
                var solveFn = azMini.AzStartup_solveLayoutReal || azMini.AzStartup_solveLayout;
                if (hydrateRc === 0 && typeof solveFn === 'function') {
                    // A wasm trap here must not abort bootstrap (the stated
                    // policy above): listeners + the __azProbe diagnostics
                    // hook below still need to install.
                    try {
                        var solveRc = solveFn(azState, viewportW, viewportH);
                        var solved = (typeof azMini.AzStartup_isLayoutSolved === 'function')
                            ? azMini.AzStartup_isLayoutSolved(azState) : 0;
                        var rectsLen = (typeof azMini.AzStartup_getPositionedRectsLen === 'function')
                            ? azMini.AzStartup_getPositionedRectsLen(azState) : 0;
                        console.info('[azul-web] solveLayout rc=' + solveRc +
                                     ' solved=' + solved + ' rects_len=' + rectsLen);
                        var appliedRects = azApplySolvedRects();
                        console.info('[azul-web] applied ' + appliedRects +
                                     ' solved rects to the DOM');
                    } catch (e) {
                        console.error('[azul-web] solveLayout TRAPPED:', e && e.message);
                    }
                }
            }
        }
    }

    // M9-2 probe hook: expose the layout cb + buildLayoutInfo on the
    // window so we can drive an end-to-end test
    // from a Node fetch without bootstrapping the full DOM. Harmless
    // in production (no JS reads `window.__azProbe`).
    if (typeof window !== 'undefined') {
        window.__azProbe = {
            mini: azMini,
            layoutCb: azLayoutCb,
            layoutCbTableIdx: azLayoutCbTableIdx,
            refAnyPtr: azRefAnyPtr,
            modelPtr: azModelPtr,
            state: azState,
            table: azTable,
            memory: azMemory,
            // 9d-i-a: lets a headless probe drive the lock without a
            // wasm-side producer for the PointerLock patch (see
            // PATCH_KIND_POINTER_LOCK in eventloop.rs).
            setPointerLock: azSetPointerLock,
            // B3: the host registry and the request entries' table slots.
            host: azHost,
            requestEntries: { answer: azRequestAnswerTableIdx, pump: azRequestPumpTableIdx },
        };
    }

    // 5. Wire native event listeners.
    azWireListeners();

    console.info('[azul-web] bootstrap complete');
}

// =====================================================================
// M8.7c-3 hydration. We read the server-embedded az-hydrate block
// for the user's type_id + initial data, then call mini's lifted
// `AzStartup_hydrate(type_id_lo, type_id_hi, data_ptr, data_size)`
// to build the wasm-side RefAny tree. The hydrate fn allocates
// RefCountInner + RefAny via Box::new (routed through __rust_alloc,
// our bump allocator) — so the field offsets / pointer widths
// automatically match what the lifted cb expects.
//
// We only have to hand JS-layout the *user's data* (which is
// type-specific and can't be Rust-side without per-type codegen).
// For hello-world's MyDataModel that's a single u32 counter at
// offset 0; future types might serialize via postcard or json and
// the lifted user `_fromJson` would take over (lifting that adds a
// hidden-return wrapper variant — out of scope today).
// =====================================================================
// An unmatched indirect dispatch returns as if the call had succeeded, so the
// damage surfaces far from its cause. Print the FIRST unmatched PC and the
// ordered ring rather than the last one, which is usually downstream noise
// produced by a caller already running on a garbage return value.
function azUnmatchedDispatches() {
    try {
        var dv = new DataView(azMemory.buffer);
        var n = dv.getUint32(0x40158, true);
        if (!n) { return; }
        var ring = [];
        for (var i = 0; i < 16 && i < n; i++) {
            ring.push('0x' + dv.getUint32(0x409C0 + 4 * i, true).toString(16));
        }
        console.error('[azul-web] unmatched indirect dispatches: ' + n
            + '  first=0x' + dv.getUint32(0x409B0, true).toString(16)
            + '  last=0x' + dv.getUint32(0x40900, true).toString(16)
            + '  ring=[' + ring.join(' ') + ']');
    } catch (e) { /* memory detached */ }
}
function azHydrate() {
    var script = document.getElementById('az-hydrate');
    if (!script) {
        console.warn('[azul-web] no #az-hydrate block in HTML — cb path will get a null refany');
        return;
    }
    var payload;
    try {
        payload = JSON.parse(script.textContent);
    } catch (e) {
        console.error('[azul-web] az-hydrate JSON parse failed:', e);
        return;
    }
    var typeIdBigInt = BigInt(payload.type_id);
    var typeIdLo = Number(typeIdBigInt & 0xFFFFFFFFn);
    var typeIdHi = Number((typeIdBigInt >> 32n) & 0xFFFFFFFFn);
    var counter = (typeof payload.json === 'number') ? payload.json : 0;

    // S1 generic hydration: the server embeds the model's
    // exact byte image ("size" + "bytes" hex). Allocate the REAL model
    // size and restore every byte — any plain-old-data model now
    // round-trips (the legacy path alloc'd 4 bytes and only restored
    // hello-world's int; bigger models corrupted the bump heap).
    var modelSize = (typeof payload.size === 'number' && payload.size > 0) ? payload.size : 4;
    azModelPtr = azMini.AzStartup_alloc(modelSize);
    if (!azModelPtr) {
        console.error('[azul-web] hydrate alloc(' + modelSize + ') failed');
        return;
    }
    // Reflection path FIRST: a model whose fields hold pointers (String,
    // Vec, …) cannot be restored from its native byte image — those
    // addresses belong to the server process and the first deref in the
    // guest leaves linear memory (AzWriter's DocState.export_path). When
    // the app registered a deserializer, the server ships its synth
    // address and the state travels as JSON instead.
    // See doc/web-json-hydrate-plan.md.
    var deserFn = (typeof payload.deserialize_fn === 'number') ? payload.deserialize_fn : 0;
    var usedJsonHydrate = false;
    if (deserFn !== 0 && payload.json !== null && typeof payload.json === 'object'
        && typeof azMini.AzStartup_hydrateJson === 'function') {
        var jsonText = JSON.stringify(payload.json);
        var jsonBytes = new TextEncoder().encode(jsonText);
        var jsonPtr = azMini.AzStartup_alloc(jsonBytes.length);
        if (jsonPtr) {
            new Uint8Array(azMemory.buffer, jsonPtr, jsonBytes.length).set(jsonBytes);
            azMini.AzStartup_registerStateDeserializer(azState, BigInt(deserFn));
            var jr = azMini.AzStartup_hydrateJson(azState, jsonPtr, jsonBytes.length);
            if (jr) {
                azRefAnyPtr = jr;
                usedJsonHydrate = true;
                console.info('[azul-web] hydrate via JSON reflection: refany=' + jr
                    + ' (' + jsonBytes.length + ' bytes of state)');
            } else {
                // Loud, and NOT silently downgraded to the raw-byte path —
                // that is exactly the corruption this exists to avoid.
                console.error('[azul-web] AzStartup_hydrateJson failed (deserializer 0x'
                    + deserFn.toString(16) + ') — app state will be missing');
                azUnmatchedDispatches();
            }
        }
    }
    if (usedJsonHydrate) {
        // refany already built guest-side; skip the byte-image path below.
    } else if (typeof payload.bytes === 'string' && payload.bytes.length === modelSize * 2) {
        var mem = new Uint8Array(azMemory.buffer, azModelPtr, modelSize);
        for (var bi = 0; bi < modelSize; bi++) {
            mem[bi] = parseInt(payload.bytes.substr(bi * 2, 2), 16);
        }
    } else {
        // Legacy fallback: a single int in "json" (hello-world's counter).
        new DataView(azMemory.buffer).setUint32(azModelPtr, counter >>> 0, true);
    }

    // Hand to AzStartup_hydrate — the mini-side fn does the
    // RefCountInner + RefAny construction in lifted Rust code, no
    // hand-laid-out JS bytes.
    if (!usedJsonHydrate) {
        azRefAnyPtr = azMini.AzStartup_hydrate(typeIdLo, typeIdHi, azModelPtr, modelSize);
    }
    if (!azRefAnyPtr) {
        console.error('[azul-web] AzStartup_hydrate returned 0');
        return;
    }
    // M9-6: hand model_ptr + display node_idx to mini so the
    // wasm-side AzStartup_dispatchEvent can read the updated
    // counter + emit SetText patches without JS round-trips.
    if (typeof azMini.AzStartup_setRefAny === 'function') {
        azMini.AzStartup_setRefAny(azState, azRefAnyPtr);
    }
    if (typeof azMini.AzStartup_setModelPtr === 'function') {
        azMini.AzStartup_setModelPtr(azState, azModelPtr);
    }
    if (typeof azMini.AzStartup_setDisplayNode === 'function') {
        // node_idx 1 = the counter text node (id="az_1"). Hardcoded
        // for hello-world; M9-3b's wasm-resident StyledDom walk
        // will discover this automatically per route.
        azMini.AzStartup_setDisplayNode(azState, 1);
    }
    console.info('[azul-web] hydrate ok: refany=' + azRefAnyPtr +
                 ' model=' + azModelPtr +
                 ' counter=' + counter + ' type_id=' + payload.type_id);
}

// M9-6: azInvokeCbDirect + azNodeIdxFromEvent regex removed.
//   - Hit-test now happens wasm-side via AzStartup_hitTest, called
//     from AzStartup_dispatchEvent when it sees node_idx=SENTINEL.
//   - Cb dispatch happens wasm-side via __az_call_indirect inside
//     AzStartup_dispatchEvent, using the hydrated refany_ptr.
//   - Patch emission happens wasm-side via AzStartup_buildCounterPatch
//     inside the same call; JS just applies the returned TLV stream.
// The DOM id="az_N" attributes are now decorative (CSS only).

function azModifierBits(e) {
    var bits = 0;
    if (e.shiftKey) bits |= 1;
    if (e.ctrlKey)  bits |= 2;
    if (e.altKey)   bits |= 4;
    if (e.metaKey)  bits |= 8;
    return bits;
}

// data-az-ev attribute value → EVT_* kind int, for
// AzStartup_registerCbNodeKind. Unknown names register as EVT_CLICK.
function azEvNameToKind(name) {
    switch (name) {
        case 'click':       return EVT_CLICK;
        case 'mousedown':   return EVT_MOUSEDOWN;
        case 'mouseup':     return EVT_MOUSEUP;
        case 'dblclick':    return EVT_DBLCLICK;
        case 'wheel':       return EVT_WHEEL;
        case 'keydown':     return EVT_KEYDOWN;
        case 'keyup':       return EVT_KEYUP;
        case 'focus':       return EVT_FOCUSIN;
        case 'blur':        return EVT_FOCUSOUT;
        case 'scroll':      return EVT_SCROLL;
        // S1 : the rest of the html_render.rs vocabulary.
        case 'mousemove':   return EVT_MOUSEMOVE;
        case 'mouseover':   return EVT_MOUSEOVER;
        case 'mouseenter':  return EVT_MOUSEENTER;
        case 'mouseleave':  return EVT_MOUSELEAVE;
        case 'contextmenu': return EVT_CONTEXTMENU;
        case 'input':       return EVT_KEYDOWN;     // text input dispatches via azDispatchWithText(EVT_KEYDOWN)
        case 'resize':      return EVT_RESIZE;
        // 9d-i-a: html_render.rs emits these for WindowEventFilter::RawMouseMotion
        // / PointerLockChange; the loader synthesises both (see azWireListeners).
        case 'rawmousemotion':    return EVT_RAWMOUSEMOTION;
        case 'pointerlockchange': return EVT_POINTERLOCKCHANGE;
        default:            return EVT_CLICK;
    }
}

// S1 : derive the az_N node_idx from a DOM event's target.
// Needed for events whose semantics are target-based, not position-based:
// focusin/out, mouseenter, and especially mouseleave (whose coordinates lie
// OUTSIDE the node — bbox hit-testing them would resolve the wrong node).
function azNodeIdxFromTarget(domEvent) {
    var el = domEvent && domEvent.target;
    while (el && el.getAttribute) {
        var id = el.id || '';
        if (id.indexOf('az_') === 0) {
            var n = parseInt(id.slice(3), 10);
            if (!isNaN(n)) return n;
        }
        el = el.parentElement;
    }
    return SENTINEL_NO_NODE;
}

// Dispatch with the node_idx taken from the DOM target instead of the
// wasm-side bbox hit-test.
function azDispatchTargeted(kind, domEvent) {
    azDispatch(kind, domEvent, azNodeIdxFromTarget(domEvent));
}

// 10e-i / 9d-i-a: 24.8 fixed point, the wire form of a sub-pixel value.
function azFixedPoint(v) {
    return Math.round((v || 0) * AZ_FP_SCALE) | 0;
}

// 10e-i: write the coalesced/predicted sample tail at offset 24 and its
// byte length at offset 20 (`pointer_samples` in eventloop.rs):
//   n_coalesced:u32 | n_predicted:u32 | (x:i32, y:i32)*n_coalesced | (x:i32, y:i32)*n_predicted
// Overflow keeps the NEWEST coalesced samples (the segment still being
// drawn) and the FIRST predicted ones (a prediction is worth less the
// further out it reaches). `samples` = null writes an empty tail.
function azEncodePointerSamples(view, evtPtr, samples) {
    var c = (samples && samples.coalesced) || [];
    var p = (samples && samples.predicted) || [];
    if (c.length > AZ_MAX_COALESCED) c = c.slice(c.length - AZ_MAX_COALESCED);
    if (p.length > AZ_MAX_PREDICTED) p = p.slice(0, AZ_MAX_PREDICTED);
    if (c.length === 0 && p.length === 0) {
        view.setUint32(evtPtr + 20, 0, true);
        return;
    }
    var off = evtPtr + 24;
    view.setUint32(off, c.length, true);
    view.setUint32(off + 4, p.length, true);
    off += 8;
    var all = c.concat(p);
    for (var i = 0; i < all.length; i++) {
        view.setInt32(off,     azFixedPoint(all[i][0]), true);
        view.setInt32(off + 4, azFixedPoint(all[i][1]), true);
        off += 8;
    }
    view.setUint32(evtPtr + 20, 8 + 8 * all.length, true);
}

function azDispatch(kind, domEvent, nodeIdxOverride, samples) {
    var evtPtr = azMini.AzStartup_alloc(EVENT_BUFFER_SIZE);
    var outLenPtr = azMini.AzStartup_alloc(OUT_LEN_SIZE);
    if (!evtPtr || !outLenPtr) {
        console.warn('[azul-web] alloc failed for event dispatch');
        return;
    }

    var view = new DataView(azMemory.buffer);
    // Layout matches event_offset in dll/src/web/eventloop.rs.
    // M9-6: encode SENTINEL_NO_NODE so the wasm-side hit-test runs
    // (no more JS-side `id="az_N"` regex walk).
    // M11 Sprint 2: x/y now encoded as integer pixels (Math.floor)
    // so the wasm-side hitTest can compare directly against the
    // positioned-rect cache (also stored as u32 pixels).
    // f32::from_bits proved unreliable through the remill lift —
    // integer coords sidestep that conversion entirely.
    var nodeIdx = (nodeIdxOverride === undefined) ? SENTINEL_NO_NODE : nodeIdxOverride;
    // A pointermove reports button -1 ("no change"), which is not a button.
    var button = (typeof domEvent.button === 'number' && domEvent.button > 0)
        ? domEvent.button : (domEvent.keyCode || 0);
    view.setUint32(evtPtr + 0,  nodeIdx, true);
    view.setUint32(evtPtr + 4, Math.max(0, Math.floor(domEvent.clientX || 0)), true);
    view.setUint32(evtPtr + 8, Math.max(0, Math.floor(domEvent.clientY || 0)), true);
    view.setUint32(evtPtr + 12, button, true);
    view.setUint32(evtPtr + 16, azModifierBits(domEvent), true);
    // Always written: the buffer is bump-allocated and NOT zeroed, so an
    // unwritten length slot would be a previous dispatch's tail length.
    azEncodePointerSamples(view, evtPtr, samples);

    var patchesPtr = azMini.AzStartup_dispatchEvent(
        azState, kind, evtPtr, EVENT_BUFFER_SIZE, outLenPtr
    );
    var patchesLen = view.getUint32(outLenPtr, true);
    // [out_len lift bug, Task #9] dispatchEvent's `*out_len = used` store goes
    // through out_len_ptr — its 5th STACK arg, held in RBP. remill spills RBP +
    // reuses it but the lift drops the reload before the final store (uses the
    // clobbered RBP=0), so out_len stays at its 0-init. The SetText TLV is
    // SELF-DESCRIBING (kind:u8 | node_idx:u32 | payload_len:u32 | payload), so
    // recover the true length from it when the lifted out_len reads 0 — what a
    // robust loader should do regardless of the lift bug. Single-patch recovery
    // (hello-world emits one SetText); a multi-patch stream would walk the TLVs.
    // (Root fix = remill stack-arg spill/reload value-flow; deferred — handoff §8.)
    if (patchesLen === 0 && patchesPtr) {
        var pl0 = view.getUint32(patchesPtr + 5, true);
        if (pl0 > 0 && pl0 < 64) patchesLen = 9 + pl0;
    }
    console.debug('[azul-web] dispatch kind=' + kind +
                  ' → patches_ptr=' + patchesPtr + ' patches_len=' + patchesLen);

    if (patchesPtr && patchesLen) {
        azApplyPatches(patchesPtr, patchesLen);
    }

    azMini.AzStartup_free(evtPtr, EVENT_BUFFER_SIZE);
    azMini.AzStartup_free(outLenPtr, OUT_LEN_SIZE);
}

// TLV patch-stream decoder. M11 Sprint 3 schema:
//   kind:u8 | node_idx:u32 LE | payload_len:u32 LE | payload[payload_len]
//
// Kinds — keep in sync with eventloop.rs PATCH_KIND_* constants:
//   1  SetText           — payload = UTF-8 text bytes
//   2  SetAttr           — payload = name:cstr | value:cstr
//   3  RemoveAttr        — payload = name:cstr
//   4  SetInlineStyle    — payload = css_text bytes
//   5  RemoveNode        — payload empty
//   6  InsertNode        — payload = parent_node_idx:u32 | html_or_blob bytes
//   7  MoveNode          — payload = new_parent_idx:u32 | new_sibling_idx:u32
//   8  ReplaceSubtree    — payload = new_subtree_html bytes
//   9  Focus             — payload empty
//   10 ScrollTo          — payload = x:i32 | y:i32
//   11 AddClass          — payload = class name bytes
//   12 RemoveClass       — payload = class name bytes
function azDecodeCstr(view, payloadOff, payloadEnd) {
    // Read NUL-terminated bytes starting at payloadOff; returns
    // (string, bytes_consumed_incl_NUL). If no NUL found before
    // payloadEnd, returns the rest of the slice.
    var end = payloadOff;
    while (end < payloadEnd && view.getUint8(end) !== 0) end++;
    var bytes = new Uint8Array(azMemory.buffer, payloadOff, end - payloadOff);
    var s = new TextDecoder().decode(bytes);
    return [s, (end < payloadEnd ? (end - payloadOff + 1) : (end - payloadOff))];
}

// =====================================================================
// M11.5: render the wasm-computed geometry. The positioned-rect cache is
// the layout source of truth (AzStartup_hitTest already tests against
// it); leaving the server's CSS approximation on screen meant what the
// user SAW diverged from what clicks HIT. Absolutely position every
// az_N element from its solved rect. Sentinel entries (0xFFFFFFFF or
// bit-31-flagged values: text runs / anonymous / unpositioned nodes)
// keep their in-flow position inside their positioned parent.
// =====================================================================
function azApplySolvedRects() {
    if (!azMini || !azState || !azMemory) return 0;
    if (typeof azMini.AzStartup_getPositionedRectsLen !== 'function' ||
        typeof azMini.AzStartup_getPositionedRectsPtr !== 'function') return 0;
    var n = azMini.AzStartup_getPositionedRectsLen(azState) >>> 0;
    var p = azMini.AzStartup_getPositionedRectsPtr(azState) >>> 0;
    if (!n || !p) return 0;
    var dv = new DataView(azMemory.buffer);
    var applied = 0;
    // The rects are viewport-absolute (they already include azul's own
    // root padding), so the positioning context must sit at the origin.
    document.body.style.margin = '0';
    document.body.style.position = 'relative';
    for (var i = 0; i < n; i++) {
        var o = p + i * 16;
        var x = dv.getUint32(o, true),      y = dv.getUint32(o + 4, true);
        var w = dv.getUint32(o + 8, true),  h = dv.getUint32(o + 12, true);
        if (((x | y | w | h) >>> 31) !== 0) continue;
        var el = document.getElementById('az_' + i);
        if (!el) continue;
        el.style.position = 'absolute';
        el.style.left = x + 'px';
        el.style.top = y + 'px';
        el.style.width = w + 'px';
        el.style.height = h + 'px';
        el.style.boxSizing = 'border-box';
        el.style.margin = '0';
        applied++;
    }
    return applied;
}

function azApplyPatches(ptr, len) {
    var view = new DataView(azMemory.buffer);
    var off = 0;
    while (off + 9 <= len) {
        var kind        = view.getUint8(ptr + off + 0);
        var nodeIdx     = view.getUint32(ptr + off + 1, true);
        var payloadLen  = view.getUint32(ptr + off + 5, true);
        var payloadOff  = ptr + off + 9;
        var payloadEnd  = payloadOff + payloadLen;
        switch (kind) {
            case 1: { // SetText
                var bytes = new Uint8Array(azMemory.buffer, payloadOff, payloadLen);
                var text = new TextDecoder().decode(bytes);
                var el = document.getElementById('az_' + nodeIdx);
                if (el) el.textContent = text;
                break;
            }
            case 2: { // SetAttr — name\0value\0
                var pair = azDecodeCstr(view, payloadOff, payloadEnd);
                var name = pair[0];
                var valuePair = azDecodeCstr(view, payloadOff + pair[1], payloadEnd);
                var value = valuePair[0];
                var el2 = document.getElementById('az_' + nodeIdx);
                if (el2) el2.setAttribute(name, value);
                break;
            }
            case 3: { // RemoveAttr — name\0
                var name3 = azDecodeCstr(view, payloadOff, payloadEnd)[0];
                var el3 = document.getElementById('az_' + nodeIdx);
                if (el3) el3.removeAttribute(name3);
                break;
            }
            case 4: { // SetInlineStyle — css_text
                var css = new TextDecoder().decode(
                    new Uint8Array(azMemory.buffer, payloadOff, payloadLen));
                var el4 = document.getElementById('az_' + nodeIdx);
                if (el4) el4.setAttribute('style', css);
                break;
            }
            case 5: { // RemoveNode — payload empty
                var el5 = document.getElementById('az_' + nodeIdx);
                if (el5 && el5.parentNode) el5.parentNode.removeChild(el5);
                break;
            }
            case 6: { // InsertNode — parent_idx:u32 | html bytes
                if (payloadLen < 4) break;
                var parentIdx = view.getUint32(payloadOff, true);
                var htmlBytes = new Uint8Array(azMemory.buffer, payloadOff + 4, payloadLen - 4);
                var html = new TextDecoder().decode(htmlBytes);
                var parent = document.getElementById('az_' + parentIdx);
                if (parent) {
                    var tmpl = document.createElement('template');
                    tmpl.innerHTML = html;
                    if (tmpl.content.firstElementChild) {
                        parent.appendChild(tmpl.content.firstElementChild);
                    }
                }
                break;
            }
            case 9: { // Focus
                var el9 = document.getElementById('az_' + nodeIdx);
                if (el9 && typeof el9.focus === 'function') el9.focus();
                break;
            }
            case 10: { // ScrollTo — x:i32 | y:i32
                if (payloadLen < 8) break;
                var sx = view.getInt32(payloadOff, true);
                var sy = view.getInt32(payloadOff + 4, true);
                var el10 = document.getElementById('az_' + nodeIdx);
                if (el10) el10.scrollTo(sx, sy);
                break;
            }
            case 11: { // AddClass
                var cn = new TextDecoder().decode(
                    new Uint8Array(azMemory.buffer, payloadOff, payloadLen));
                var el11 = document.getElementById('az_' + nodeIdx);
                if (el11) el11.classList.add(cn);
                break;
            }
            case 12: { // RemoveClass
                var cn12 = new TextDecoder().decode(
                    new Uint8Array(azMemory.buffer, payloadOff, payloadLen));
                var el12 = document.getElementById('az_' + nodeIdx);
                if (el12) el12.classList.remove(cn12);
                break;
            }
            case 13: { // PointerLock — payload = locked:u8 (9d-i-a)
                azSetPointerLock(payloadLen >= 1 && view.getUint8(payloadOff) !== 0);
                break;
            }
            default:
                console.debug('[azul-web] unknown patch kind:', kind);
        }
        off += 9 + payloadLen;
    }
}

function azWireListeners() {
    // M11 Sprint 4: wire the event kinds the bench (Sprint 6) needs.
    // Each listener encodes its event into the fixed 256-byte buffer
    // via azDispatch + dispatches to mini.AzStartup_dispatchEvent.
    // The wasm-side dispatcher honors the `kind` arg and routes to
    // the matching cb (input → on_input, keydown → on_keydown, …).
    //
    // Skipping touch/drag/composition/wheel for now — those need
    // variable-width TLV payloads beyond the fixed 256-byte header
    // (the M11 plan's Stage A.6 deferred work).
    document.body.addEventListener('click',     function(e) { azDispatch(EVT_CLICK,     e); });
    document.body.addEventListener('dblclick',  function(e) { azDispatch(EVT_DBLCLICK,  e); });
    // 10e-i: the mouse* trio is bound as POINTER events. Same wire kinds
    // (MOUSEDOWN/MOUSEUP/MOUSEMOVE — the html_render.rs names are
    // unchanged), but a PointerEvent carries what a MouseEvent cannot:
    // `getCoalescedEvents()` — the sub-frame positions the browser merged
    // into this one, oldest first, the LAST being the event's own — and
    // `getPredictedEvents()` — where it expects the pointer to go next.
    // Both ride in the event tail (azEncodePointerSamples) and land in the
    // wasm state's mirror of `TouchState::coalesced_points` /
    // `predicted_points`, the same lists iOS fills from coalescedTouches.
    var azPendingCoalesced = [];
    var azPendingPredicted = [];
    function azCollectSamples(e) {
        var c = (typeof e.getCoalescedEvents === 'function') ? e.getCoalescedEvents() : null;
        if (!c || c.length === 0) c = [e];
        for (var i = 0; i < c.length; i++) {
            azPendingCoalesced.push([c[i].clientX || 0, c[i].clientY || 0]);
        }
        // +1: the newest entry is the dispatched event's own position and is
        // popped again in azTakeSamples.
        if (azPendingCoalesced.length > AZ_MAX_COALESCED + 1) {
            azPendingCoalesced.splice(0, azPendingCoalesced.length - (AZ_MAX_COALESCED + 1));
        }
        // Replaced, not accumulated: only the newest prediction means anything.
        var p = (typeof e.getPredictedEvents === 'function') ? e.getPredictedEvents() : null;
        azPendingPredicted = [];
        for (var j = 0; p && j < p.length && j < AZ_MAX_PREDICTED; j++) {
            azPendingPredicted.push([p[j].clientX || 0, p[j].clientY || 0]);
        }
    }
    // Everything captured since the previous dispatch, minus the dispatched
    // event's own sample — `TouchState::coalesced_points` does not repeat
    // the current point either.
    function azTakeSamples() {
        var coalesced = azPendingCoalesced;
        var predicted = azPendingPredicted;
        azPendingCoalesced = [];
        azPendingPredicted = [];
        coalesced.pop();
        return { coalesced: coalesced, predicted: predicted };
    }
    document.body.addEventListener('pointerdown', function(e) {
        azCollectSamples(e);
        azDispatch(EVT_MOUSEDOWN, e, undefined, azTakeSamples());
    });
    document.body.addEventListener('pointerup', function(e) {
        azCollectSamples(e);
        azDispatch(EVT_MOUSEUP, e, undefined, azTakeSamples());
    });
    // S1: keyboard routes wasm-side to the focused node (or
    // broadcasts to kind-registered nodes); pass the DOM target as a hint
    // when the browser knows it (input fields).
    document.body.addEventListener('keydown',   function(e) { azDispatchTargeted(EVT_KEYDOWN,   e); });
    document.body.addEventListener('keyup',     function(e) { azDispatchTargeted(EVT_KEYUP,     e); });
    // Focus events bubble via `focusin`/`focusout` (the bubbling
    // variants — `focus`/`blur` don't bubble to body). Target-routed:
    // focus semantics are about the element, not the pointer position.
    document.body.addEventListener('focusin',   function(e) { azDispatchTargeted(EVT_FOCUSIN,   e); });
    document.body.addEventListener('focusout',  function(e) { azDispatchTargeted(EVT_FOCUSOUT,  e); });
    // S1: pointer-move, rAF-throttled — at most one dispatch per frame,
    // always the most recent position. 10e-i: the throttle no longer LOSES
    // the positions it skips — every event's samples are collected as it
    // arrives and the frame's dispatch carries all of them in its tail.
    var azPendingMove = null;
    document.body.addEventListener('pointermove', function(e) {
        // 9d-i-a: while the pointer is locked, clientX/Y freeze and the
        // motion is in movementX/Y — feed the raw-motion path as well.
        if (azPointerLocked) azNoteRawMotion(e);
        azCollectSamples(e);
        var first = azPendingMove === null;
        azPendingMove = e;
        if (first) {
            requestAnimationFrame(function() {
                var ev = azPendingMove;
                azPendingMove = null;
                if (ev && azState) azDispatch(EVT_MOUSEMOVE, ev, undefined, azTakeSamples());
            });
        }
    });
    // 9d-i-a: the lock flag is what the BROWSER reports. `pointerlockchange`
    // fires for a granted request, for exitPointerLock, for Escape, and for
    // the browser taking the lock away on its own — every one of them lands
    // in the wasm state's `is_cursor_locked` through the same event, so the
    // flag can never claim a lock that is not held. A REFUSED request fires
    // `pointerlockerror` and no change: nothing to report, the flag is
    // already right.
    document.addEventListener('pointerlockchange', function() {
        azPointerLocked = document.pointerLockElement != null;
        if (!azPointerLocked) { azRawDx = 0; azRawDy = 0; }
        if (azState) azDispatchRaw(EVT_POINTERLOCKCHANGE, 0, 0, azPointerLocked ? 1 : 0);
    });
    document.addEventListener('pointerlockerror', function() {
        console.warn('[azul-web] requestPointerLock was refused by the browser');
    });
    // S1: wheel = azul's Scroll event at the pointer position (desktop
    // parity: the wheel scrolls whatever node is under the cursor).
    // `passive` keeps native scrolling smooth.
    document.body.addEventListener('wheel', function(e) {
        azDispatch(EVT_SCROLL, e);
    }, { passive: true });
    // S1: mouseenter/mouseleave don't bubble — capture-phase listeners on
    // body still see descendants' events. Routed by DOM TARGET (leave
    // coordinates are outside the node; never bbox-hit-test these).
    // G2-a-i: `mouseover` BUBBLES (unlike mouseenter), so a plain body
    // listener sees every descendant's entry and `azDispatch` can resolve the
    // node the same way mousemove does. It is deliberately NOT coalesced into
    // an animation frame the way mousemove is: a move is a stream where only
    // the latest sample matters, but an entry is a discrete transition and
    // dropping one loses the entry entirely.
    document.body.addEventListener('mouseover', function(e) {
        azDispatch(EVT_MOUSEOVER, e);
    });
    document.body.addEventListener('mouseenter', function(e) {
        azDispatchTargeted(EVT_MOUSEENTER, e);
    }, true);
    document.body.addEventListener('mouseleave', function(e) {
        azDispatchTargeted(EVT_MOUSELEAVE, e);
    }, true);
    // S1: right-click → azul Hover(RightMouseUp). Suppress the browser
    // menu only when the target registered a contextmenu cb (data-az-ev
    // mirrors the callback's EventFilter).
    document.body.addEventListener('contextmenu', function(e) {
        var el = e.target && e.target.closest && e.target.closest('[data-az-ev="contextmenu"]');
        if (el) e.preventDefault();
        azDispatch(EVT_CONTEXTMENU, e);
    });
    // `input` fires on every <input>/<textarea>/[contenteditable]
    // mutation — bench's row-edit cells need this.
    document.body.addEventListener('input', function(e) {
        // Encode the new text value into the event_bytes scratch
        // region past the fixed header so the cb can read it.
        azDispatchWithText(EVT_KEYDOWN, e, e.target && e.target.value || '');
    });
    // Scroll on window for the page-level cb; scroll on body for
    // overflow containers.
    window.addEventListener('scroll', function(e) {
        azDispatchScroll(EVT_SCROLL, window.scrollX, window.scrollY);
    });
    window.addEventListener('resize', function(e) {
        azDispatchResize(window.innerWidth, window.innerHeight);
    });
}

// =====================================================================
// 9d-i-a: pointer lock + raw motion (the web `handle_set_pointer_lock`
// and X11's `handle_xi_raw_motion`, in one place).
//
// Request direction: the PointerLock patch (kind 13, the web form of
// `CallbackChange::SetPointerLock`) calls azSetPointerLock, which asks
// the browser and NOTHING ELSE — the flag only changes when the browser
// answers through `pointerlockchange` (wired in azWireListeners).
// Motion direction: while locked, every pointermove's movementX/Y is
// accumulated and flushed once per frame as RAWMOUSEMOTION, which the
// wasm side drops unless ITS lock flag is set (the X11 gate).
// =====================================================================
var azPointerLocked = false;
var azRawDx = 0, azRawDy = 0, azRawDevice = 0, azRawArmed = false;

function azSetPointerLock(locked) {
    var el = document.getElementById('az-body') || document.body;
    if (locked) {
        if (!el || document.pointerLockElement === el) return;
        if (typeof el.requestPointerLock !== 'function') {
            console.warn('[azul-web] pointer lock is not available here');
            return;
        }
        try {
            // Newer browsers return a promise that rejects on refusal; older
            // ones return undefined and fire pointerlockerror instead.
            var r = el.requestPointerLock();
            if (r && typeof r.catch === 'function') {
                r.catch(function(err) {
                    console.warn('[azul-web] requestPointerLock refused:', err && err.message);
                });
            }
        } catch (err) {
            console.warn('[azul-web] requestPointerLock threw:', err && err.message);
        }
    } else if (document.pointerLockElement && typeof document.exitPointerLock === 'function') {
        document.exitPointerLock();
    }
}

function azNoteRawMotion(e) {
    azRawDx += e.movementX || 0;
    azRawDy += e.movementY || 0;
    azRawDevice = e.pointerId || 0;
    if (azRawArmed) return;
    azRawArmed = true;
    requestAnimationFrame(function() {
        azRawArmed = false;
        var dx = azRawDx, dy = azRawDy;
        azRawDx = 0; azRawDy = 0;
        if ((dx !== 0 || dy !== 0) && azPointerLocked && azState) {
            azDispatchRaw(EVT_RAWMOUSEMOTION, azFixedPoint(dx), azFixedPoint(dy), azRawDevice);
        }
    });
}

// Header-only dispatch with SIGNED x/y and an explicit BUTTON_OR_KEY, for
// the events that have no DOM event object worth encoding: raw motion
// (dx, dy, pointerId) and the lock flag (0, 0, held).
function azDispatchRaw(kind, x, y, buttonOrKey) {
    var evtPtr = azMini.AzStartup_alloc(EVENT_BUFFER_SIZE);
    var outLenPtr = azMini.AzStartup_alloc(OUT_LEN_SIZE);
    if (!evtPtr || !outLenPtr) return;
    var view = new DataView(azMemory.buffer);
    view.setUint32(evtPtr + 0,  SENTINEL_NO_NODE, true);
    view.setInt32(evtPtr + 4,   x | 0, true);
    view.setInt32(evtPtr + 8,   y | 0, true);
    view.setUint32(evtPtr + 12, buttonOrKey >>> 0, true);
    view.setUint32(evtPtr + 16, 0, true);
    view.setUint32(evtPtr + 20, 0, true);
    var patchesPtr = azMini.AzStartup_dispatchEvent(
        azState, kind, evtPtr, EVENT_BUFFER_SIZE, outLenPtr,
    );
    var patchesLen = view.getUint32(outLenPtr, true);
    if (patchesPtr && patchesLen) azApplyPatches(patchesPtr, patchesLen);
    azMini.AzStartup_free(evtPtr, EVENT_BUFFER_SIZE);
    azMini.AzStartup_free(outLenPtr, OUT_LEN_SIZE);
}

// M11 Sprint 4 — kind-specific encoders.
//
// All extend the fixed header with payload bytes past offset 20:
//   bytes 20..24 = payload_len (u32 LE)
//   bytes 24..   = payload[payload_len]

function azDispatchWithText(kind, domEvent, text) {
    var evtPtr = azMini.AzStartup_alloc(EVENT_BUFFER_SIZE);
    var outLenPtr = azMini.AzStartup_alloc(OUT_LEN_SIZE);
    if (!evtPtr || !outLenPtr) return;
    var view = new DataView(azMemory.buffer);
    view.setUint32(evtPtr + 0,  SENTINEL_NO_NODE, true);
    view.setUint32(evtPtr + 4,  Math.max(0, Math.floor(domEvent.clientX || 0)), true);
    view.setUint32(evtPtr + 8,  Math.max(0, Math.floor(domEvent.clientY || 0)), true);
    view.setUint32(evtPtr + 12, domEvent.keyCode || 0, true);
    view.setUint32(evtPtr + 16, azModifierBits(domEvent), true);
    // Pack text bytes at offset 20+ (u32 length followed by UTF-8).
    var bytes = new TextEncoder().encode(text);
    var maxText = EVENT_BUFFER_SIZE - 24;
    var n = Math.min(bytes.length, maxText);
    view.setUint32(evtPtr + 20, n, true);
    new Uint8Array(azMemory.buffer, evtPtr + 24, n).set(bytes.subarray(0, n));

    var patchesPtr = azMini.AzStartup_dispatchEvent(
        azState, kind, evtPtr, EVENT_BUFFER_SIZE, outLenPtr,
    );
    var patchesLen = view.getUint32(outLenPtr, true);
    if (patchesPtr && patchesLen) azApplyPatches(patchesPtr, patchesLen);
    azMini.AzStartup_free(evtPtr, EVENT_BUFFER_SIZE);
    azMini.AzStartup_free(outLenPtr, OUT_LEN_SIZE);
}

function azDispatchScroll(kind, scrollX, scrollY) {
    var evtPtr = azMini.AzStartup_alloc(EVENT_BUFFER_SIZE);
    var outLenPtr = azMini.AzStartup_alloc(OUT_LEN_SIZE);
    if (!evtPtr || !outLenPtr) return;
    var view = new DataView(azMemory.buffer);
    view.setUint32(evtPtr + 0,  SENTINEL_NO_NODE, true);
    view.setUint32(evtPtr + 4,  Math.max(0, Math.floor(scrollX)), true);
    view.setUint32(evtPtr + 8,  Math.max(0, Math.floor(scrollY)), true);
    view.setUint32(evtPtr + 12, 0, true);
    view.setUint32(evtPtr + 16, 0, true);
    view.setUint32(evtPtr + 20, 0, true);
    var patchesPtr = azMini.AzStartup_dispatchEvent(
        azState, kind, evtPtr, EVENT_BUFFER_SIZE, outLenPtr,
    );
    var patchesLen = view.getUint32(outLenPtr, true);
    if (patchesPtr && patchesLen) azApplyPatches(patchesPtr, patchesLen);
    azMini.AzStartup_free(evtPtr, EVENT_BUFFER_SIZE);
    azMini.AzStartup_free(outLenPtr, OUT_LEN_SIZE);
}

function azDispatchResize(w, h) {
    var evtPtr = azMini.AzStartup_alloc(EVENT_BUFFER_SIZE);
    var outLenPtr = azMini.AzStartup_alloc(OUT_LEN_SIZE);
    if (!evtPtr || !outLenPtr) return;
    var view = new DataView(azMemory.buffer);
    view.setUint32(evtPtr + 0,  SENTINEL_NO_NODE, true);
    view.setUint32(evtPtr + 4,  Math.max(0, Math.floor(w)), true);
    view.setUint32(evtPtr + 8,  Math.max(0, Math.floor(h)), true);
    view.setUint32(evtPtr + 12, 0, true);
    view.setUint32(evtPtr + 16, 0, true);
    var patchesPtr = azMini.AzStartup_dispatchEvent(
        azState, EVT_RESIZE, evtPtr, EVENT_BUFFER_SIZE, outLenPtr,
    );
    var patchesLen = view.getUint32(outLenPtr, true);
    if (patchesPtr && patchesLen) azApplyPatches(patchesPtr, patchesLen);
    azMini.AzStartup_free(evtPtr, EVENT_BUFFER_SIZE);
    azMini.AzStartup_free(outLenPtr, OUT_LEN_SIZE);
    // Re-run layout against the new viewport (prefer the real solver, as
    // bootstrap does) and re-apply the solved geometry to the DOM.
    var reSolve = azMini.AzStartup_solveLayoutReal || azMini.AzStartup_solveLayout;
    if (typeof reSolve === 'function') {
        try {
            reSolve(azState, Math.floor(w), Math.floor(h));
            azApplySolvedRects();
        } catch (e) {
            console.error('[azul-web] resize re-solve TRAPPED:', e && e.message);
        }
    }
}

// =====================================================================
// Internal-link navigation (SPA-style, unchanged from M4).
// =====================================================================
function azNavigate(path) {
    fetch(path)
    .then(function(r) { return r.text(); })
    .then(function(html) {
        if (html) {
            history.pushState(null, '', path);
            document.open();
            document.write(html);
            document.close();
        }
    })
    .catch(function(err) { console.error('[azul-web] navigation error:', err); });
}

document.querySelectorAll('a[href^="/"]').forEach(function(el) {
    el.addEventListener('click', function(e) {
        var href = el.getAttribute('href');
        if (!href || href.startsWith('/az/')) return;
        e.preventDefault();
        azNavigate(href);
    });
});

window.addEventListener('popstate', function() {
    fetch(location.pathname)
    .then(function(r) { return r.text(); })
    .then(function(html) {
        if (html) {
            document.open();
            document.write(html);
            document.close();
        }
    });
});

// Settle accounting: the pending count taken at script start drops when
// azBootstrap resolves OR rejects — a wedged count would make
// __az_settled wait forever, so failure must also settle.
function azBootstrapTracked() {
    Promise.resolve()
        .then(azBootstrap)
        .catch(function(e) {
            // The stack is the diagnosis: wasm frames name the trapping
            // function (wasm-function[N]:0x... → symbol).
            console.error('[azul-web] bootstrap FAILED:', (e && (e.stack || e.message)) || e);
            try {
                azUnmatchedDispatches();
            } catch (e2) { /* no memory yet */ }
        })
        .then(function() { window.__az_pending--; });
}
if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', azBootstrapTracked);
} else {
    azBootstrapTracked();
}
})();
"#;

#[cfg(test)]
#[path = "loader_js_host_test.rs"]
mod loader_js_host_test;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::eventloop::event_kind;

    /// Verifies `EVT_*` wire codes in `azul-loader.js` match `event_kind` in Rust so event
    /// routing cannot silently drift across the JS/Rust boundary.
    #[test]
    fn the_loader_event_kinds_match_the_rust_wire_codes() {
        let js = generate_loader_js();
        for (name, expected) in [
            ("CLICK", event_kind::CLICK),
            ("MOUSEDOWN", event_kind::MOUSEDOWN),
            ("MOUSEUP", event_kind::MOUSEUP),
            ("MOUSEMOVE", event_kind::MOUSEMOVE),
            ("DBLCLICK", event_kind::DBLCLICK),
            ("WHEEL", event_kind::WHEEL),
            ("KEYDOWN", event_kind::KEYDOWN),
            ("KEYUP", event_kind::KEYUP),
            ("FOCUSIN", event_kind::FOCUSIN),
            ("FOCUSOUT", event_kind::FOCUSOUT),
            ("RESIZE", event_kind::RESIZE),
            ("SCROLL", event_kind::SCROLL),
            ("MOUSEENTER", event_kind::MOUSEENTER),
            ("MOUSELEAVE", event_kind::MOUSELEAVE),
            ("CONTEXTMENU", event_kind::CONTEXTMENU),
            ("MOUSEOVER", event_kind::MOUSEOVER),
            ("RAWMOUSEMOTION", event_kind::RAWMOUSEMOTION),
            ("POINTERLOCKCHANGE", event_kind::POINTERLOCKCHANGE),
        ] {
            // Matches `var EVT_NAME = N;` allowing the loader's alignment
            // padding between the name and the `=`.
            let needle = format!("var EVT_{name} ");
            let decl = js
                .lines()
                .find(|l| {
                    l.trim_start().starts_with(&needle)
                        || l.trim_start().starts_with(&format!("var EVT_{name}="))
                })
                .unwrap_or_else(|| panic!("the loader declares no EVT_{name}"));
            let value: u32 = decl
                .split('=')
                .nth(1)
                .and_then(|rhs| rhs.trim().trim_end_matches(';').split_whitespace().next())
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(|| panic!("could not parse a value from {decl:?}"));
            assert_eq!(
                value, expected,
                "EVT_{name} is {value} in the loader but {expected} in event_kind"
            );
        }
    }

    /// Verifies `mouseover` decodes to `EVT_MOUSEOVER` rather than `EVT_MOUSEMOVE` so entry
    /// subscribers fire only on entry.
    #[test]
    fn a_browser_mouseover_no_longer_decodes_as_a_move() {
        let js = generate_loader_js();
        assert!(
            js.contains("case 'mouseover':   return EVT_MOUSEOVER;"),
            "the loader must decode mouseover to its own kind"
        );
        assert!(
            !js.contains("case 'mouseover':   return EVT_MOUSEMOVE;"),
            "mouseover must not decode as a move"
        );
        assert!(
            js.contains("addEventListener('mouseover'"),
            "nothing would produce the kind without a listener"
        );
    }

    /// Reads `var NAME = N;` out of the loader, tolerating alignment padding.
    fn js_var(js: &str, name: &str) -> u32 {
        let decl = js
            .lines()
            .map(str::trim_start)
            .find(|l| {
                l.starts_with(&format!("var {name} ")) || l.starts_with(&format!("var {name}="))
            })
            .unwrap_or_else(|| panic!("the loader declares no {name}"));
        decl.split('=')
            .nth(1)
            .and_then(|rhs| rhs.trim().trim_end_matches(';').split_whitespace().next())
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| panic!("could not parse a value from {decl:?}"))
    }

    /// Verifies pointer-sample tail constants (`AZ_MAX_COALESCED`, `AZ_MAX_PREDICTED`,
    /// `AZ_FP_SCALE`, `EVENT_BUFFER_SIZE`) match the Rust codec.
    #[test]
    fn the_loader_sample_tail_matches_the_rust_codec() {
        use crate::web::eventloop::{fixed_point, pointer_samples};
        let js = generate_loader_js();
        assert_eq!(
            js_var(&js, "AZ_MAX_COALESCED") as usize,
            pointer_samples::MAX_COALESCED
        );
        assert_eq!(
            js_var(&js, "AZ_MAX_PREDICTED") as usize,
            pointer_samples::MAX_PREDICTED
        );
        assert_eq!(js_var(&js, "AZ_FP_SCALE") as f32, fixed_point::SCALE);
        assert_eq!(
            js_var(&js, "EVENT_BUFFER_SIZE"),
            crate::web::eventloop::EVENT_BYTES_LEN
        );
    }

    /// Verifies `pointerdown`/`pointerup`/`pointermove` bind instead of `mouse*` so coalesced
    /// and predicted pointer samples are forwarded.
    #[test]
    fn pointer_events_replace_the_mouse_trio_and_forward_their_samples() {
        let js = generate_loader_js();
        for bound in ["pointerdown", "pointerup", "pointermove"] {
            assert!(
                js.contains(&format!("addEventListener('{bound}'")),
                "the loader must bind {bound}"
            );
        }
        for gone in ["mousedown", "mouseup", "mousemove"] {
            assert!(
                !js.contains(&format!("addEventListener('{gone}'")),
                "binding {gone} next to its pointer twin would dispatch every press twice"
            );
        }
        assert!(
            js.contains("getCoalescedEvents()"),
            "coalesced samples are read off the event"
        );
        assert!(
            js.contains("getPredictedEvents()"),
            "predicted samples are read off the event"
        );
        assert!(
            js.contains("azDispatch(EVT_MOUSEMOVE, ev, undefined, azTakeSamples())"),
            "the frame's move dispatch must carry the samples the throttle skipped"
        );
    }

    /// Verifies pointer lock requests, `pointerlockchange` reporting, raw `movementX/Y` deltas,
    /// and the `PointerLock` patch decoder.
    #[test]
    fn pointer_lock_is_requested_reported_and_fed_as_raw_motion() {
        use crate::web::eventloop::PATCH_KIND_POINTER_LOCK;
        let js = generate_loader_js();
        assert!(
            js.contains("requestPointerLock()"),
            "set_pointer_lock(true) must ask the browser"
        );
        assert!(
            js.contains("exitPointerLock()"),
            "set_pointer_lock(false) must release"
        );
        assert!(
            js.contains("addEventListener('pointerlockchange'"),
            "the flag must track what the browser reports"
        );
        assert!(
            js.contains("azDispatchRaw(EVT_POINTERLOCKCHANGE, 0, 0, azPointerLocked ? 1 : 0)"),
            "every lock change must reach the wasm flag"
        );
        assert!(js.contains("e.movementX"), "raw deltas come from movementX");
        assert!(js.contains("e.movementY"), "raw deltas come from movementY");
        assert!(
            js.contains("if (azPointerLocked) azNoteRawMotion(e);"),
            "raw motion is only fed while locked (the X11 gate, JS side)"
        );
        assert!(
            js.contains(&format!(
                "case {PATCH_KIND_POINTER_LOCK}: {{ // PointerLock"
            )),
            "the PointerLock patch needs its decoder arm"
        );
        assert!(
            js.contains("case 'rawmousemotion':    return EVT_RAWMOUSEMOTION;")
                && js.contains("case 'pointerlockchange': return EVT_POINTERLOCKCHANGE;"),
            "html_render's data-az-ev names must decode to the new kinds"
        );
    }
}
