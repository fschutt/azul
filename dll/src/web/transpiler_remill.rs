//! `RemillTranspiler` -- remill-backed `Transpiler` (`web-transpiler` feature).
//!
//! Pipeline: raw `.text` -> `remill-lift-17` (LLVM IR over `%struct.State`) ->
//! `llc -mtriple=wasm32 -filetype=obj` -> `wasm-ld --no-entry --export=<sym>`.
//!
//! Isolated from GUI, event-loop, and window types: consumes `(fn_name, fn_addr, fn_size)`
//! and returns `WasmModule` bytes. Discovers tools from env vars (`$REMILL_LIFT_BIN`,
//! `$LLC`, `$LLVM_OPT`, `$LLVM_LINK`, `$WASM_LD`, `$WASM_OPT`), workspace `third_party/`,
//! then system paths; missing binaries make `is_available()` return `false` so callers
//! fall back to server-side dispatch.

use std::{
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
    process::Command,
};

use super::{
    lift_settings::WebLiftSettings,
    symbol_table::{self, FnClass as SymFnClass},
    transpiler::{TranspileError, Transpiler, WasmModule},
};

// Callback signature architecture: maps each api.json callback typedef to a
// JS-friendly wasm arg list plus host PCS placements in `%struct.State` (input
// register/stack slots and return register or sret pointer).
// Unrecognized callback kinds fall back to the `Callback` shape
// (`fn(AzRefAny, AzCallbackInfo) -> AzUpdate`) with a warning.

/// Guest-ABI register geometry: byte offsets in `%struct.State`.
///
/// - aarch64 (AAPCS64): args `X0..X7`, ret `X0(+X1)`, sret `X8`, `SP=1040`, `sizeof(State) ~ 1088`.
/// - x86_64 (Win64): register args `RCX, RDX, R8, R9`; arg `i >= 4` on stack at
///   `[RSP_entry + 40 + 8*(i - 4)]` (8B ret addr + 32B shadow space). Scalar ret `RAX(+RDX)`;
///   sret takes `RCX` (shifting real args right). `RAX=2216, RCX=2248, RDX=2264, RSI=2280,
///   RDI=2296, RSP=2312, RBP=2328, R8=2344, R9=2360, RIP=2472`, `sizeof(X86State)=3504` (3520 aligned).
pub(crate) mod pcs {
    #[cfg(target_arch = "aarch64")]
    pub const ARG: [u64; 8] = [544, 560, 576, 592, 608, 624, 640, 656]; // X0..X7
    #[cfg(target_arch = "aarch64")]
    pub const RET: u64 = 544; // X0
    #[cfg(target_arch = "aarch64")]
    pub const RET_HI: u64 = 560; // X1 (second word of a pair return)
    #[cfg(target_arch = "aarch64")]
    pub const SRET: u64 = 672; // X8 — AAPCS64 Indirect Result Location
    #[cfg(target_arch = "aarch64")]
    pub const SP: u64 = 1040;
    #[cfg(target_arch = "aarch64")]
    pub const STATE_SIZE: u64 = 1088;
    /// Bytes above initial SP reserved inside `%stack_buf` (aarch64 locals sit below SP).
    #[cfg(target_arch = "aarch64")]
    pub const SP_HEADROOM: u64 = 0;
    #[cfg(target_arch = "aarch64")]
    pub const N_REG_ARGS: usize = 8;
    /// `snprintf`-family fmt/vararg slots (`__snprintf_chk(buf, maxlen, flag, slen, fmt, ...)`): `fmt=X4`, `va0=X5`.
    #[cfg(target_arch = "aarch64")]
    pub const SNPRINTF_FMT: u64 = 608; // X4
    #[cfg(target_arch = "aarch64")]
    pub const SNPRINTF_VA0: u64 = 624; // X5

    #[cfg(target_arch = "x86_64")]
    pub const ARG: [u64; 4] = [2248, 2264, 2344, 2360]; // RCX, RDX, R8, R9
    #[cfg(target_arch = "x86_64")]
    pub const RET: u64 = 2216; // RAX
    #[cfg(target_arch = "x86_64")]
    pub const RET_HI: u64 = 2264; // RDX (Rust-internal ScalarPair second word)
    #[cfg(target_arch = "x86_64")]
    pub const SRET: u64 = 2248; // RCX — hidden first arg carries the dest ptr
    /// Win64 float arg/return registers `XMM0..XMM3` (`[32 x VectorReg]` is field 1 in `%struct.X86State`, 64B stride).
    #[cfg(target_arch = "x86_64")]
    pub const XMM: [u64; 4] = [16, 80, 144, 208];
    #[cfg(target_arch = "x86_64")]
    pub const SP: u64 = 2312; // RSP
    #[cfg(target_arch = "x86_64")]
    pub const STATE_SIZE: u64 = 3520; // sizeof(X86State)=3504, 16-aligned
    /// Bytes above initial SP: 8B zeroed return address + 32B shadow space +
    /// up to 7 stack args (56B) + by-value aggregate copies at 96+.
    #[cfg(target_arch = "x86_64")]
    pub const SP_HEADROOM: u64 = 256;
    #[cfg(target_arch = "x86_64")]
    pub const N_REG_ARGS: usize = 4;
    /// Direct `snprintf(buf, len, fmt, ...)` slots on Win64 (`fmt=R8`, `va0=R9`).
    /// MSVC inline `__stdio_common_vsprintf` uses a different signature and classifies as `Leaf`.
    #[cfg(target_arch = "x86_64")]
    pub const SNPRINTF_FMT: u64 = 2344; // R8
    #[cfg(target_arch = "x86_64")]
    pub const SNPRINTF_VA0: u64 = 2360; // R9

    /// Guest-stack scratch buffer size (128 KiB avoids underflow and fits the shadow-stack slot).
    /// `StackArg` / `ByValCopyPtr` offsets are relative to `STACK_BUF_SIZE - SP_HEADROOM`.
    pub const STACK_BUF_SIZE: u64 = 128 * 1024;

    /// Guest-stack displacement (from entry SP) of integer arg `i >= N_REG_ARGS` on Win64.
    pub fn stack_arg_disp(i: usize) -> u64 {
        8 + 32 + 8 * ((i as u64).saturating_sub(N_REG_ARGS as u64))
    }

    /// PCS placement for a u32 scalar arg at position `i` of an
    /// extern "C" fn: register slot when available, guest stack
    /// otherwise (Windows x64 5th+ arg).
    pub fn wreg_arg(i: usize) -> super::Pcs {
        if i < N_REG_ARGS {
            super::Pcs::Wreg {
                state_byte_offset: ARG[i],
            }
        } else {
            super::Pcs::StackArg {
                sp_disp: stack_arg_disp(i),
                wide: false,
            }
        }
    }

    /// PCS placement for a u64 scalar arg at position `i`.
    pub fn garg64(i: usize) -> super::Pcs {
        if i < N_REG_ARGS {
            super::Pcs::GprI64 {
                state_byte_offset: ARG[i],
            }
        } else {
            super::Pcs::StackArg {
                sp_disp: stack_arg_disp(i),
                wide: true,
            }
        }
    }
}

/// PCS placement of a single wrapper arg or return slot.
#[derive(Debug, Clone)]
pub enum Pcs {
    /// Single 64-bit register slot in the GPR struct.
    /// `state_byte_offset` is the byte offset of the X<n> slot
    /// inside `%struct.State` per the lift's GEPs.
    GprI64 { state_byte_offset: u64 },
    /// Two consecutive 64-bit register slots for aggregates >8B and <=16B (e.g. `AzRefAny`).
    GprI64Pair { lo_offset: u64, hi_offset: u64 },
    /// 32-bit wasm pointer, zero-extended into a single X<n> slot.
    /// Used for `*const T` args where T is a struct passed by ptr
    /// (e.g. `*const AzCallbackInfo`).
    GprPtr32 { state_byte_offset: u64 },
    /// 32-bit primitive (e.g. bool, u32, i32) stored in the low
    /// 32 bits of a register slot (W<n>).
    Wreg { state_byte_offset: u64 },
    /// Caller-allocated destination buffer for large struct returns (>16B in `X8` on AAPCS64;
    /// >8B in hidden first arg `RCX` on Win64). Valid only as [`CallbackSignature::ret`]:
    /// appends a trailing `i32` destination ptr arg, stores it to `x8_offset` (`X8=672` on aarch64,
    /// `RCX=2248` on x86-64), and returns `i32 0`.
    HiddenPtrReturn { x8_offset: u64 },
    /// Win64 integer arg `i >= 4` on the guest stack at `[SP_entry + sp_disp]`, stored into
    /// `%stack_buf` at `(stack_size - SP_HEADROOM) + sp_disp`. `wide` selects `i64` vs zext `i32`.
    StackArg { sp_disp: u64, wide: bool },
    /// Win64 aggregate >8B passed by value via a hidden pointer to a caller-allocated copy.
    /// Keeps the `(i64 lo, i64 hi)` wasm params for loader compatibility, spills them at
    /// `SP_entry + headroom_disp`, and passes that guest address in `state_byte_offset`.
    ByValCopyPtr {
        state_byte_offset: u64,
        headroom_disp: u64,
    },
    /// Win64 already-indirect aggregate (`AzStartup_dispatchEvent` passes hydrated `refany_ptr`
    /// as `(lo = refany_ptr, hi = 0)`). Stores `lo` directly into `state_byte_offset` and
    /// discards `hi` rather than spilling and adding a second indirection (which `ByValCopyPtr` would).
    PtrFromPairLo { state_byte_offset: u64 },
    /// One `i64` wasm parameter carrying two 32-bit arguments: the low half zero-extended into
    /// `lo_offset`, the high half into `hi_offset`. Lets a 4-argument entry keep the table type of
    /// `__az_call_indirect`, `(i64, i64, i32) -> i32` (`AzRequest_hostAnswer`: pointer and length).
    SplitI64 { lo_offset: u64, hi_offset: u64 },
    /// An `i64` wasm parameter the native function does not read: it only keeps the wrapper's
    /// wasm type equal to the table type its caller uses (`AzRequest_pump`).
    Ignored64,
}

/// The wasm parameter types of `sig`'s wrapper, in order (what
/// `emit_wrapper_args_and_prologue` declares). A wrapper that mini reaches through
/// `__az_call_indirect` must have `["i64", "i64", "i32"]`.
#[must_use]
pub fn wrapper_wasm_params(sig: &CallbackSignature) -> Vec<&'static str> {
    let mut out = Vec::new();
    for pcs in &sig.args {
        match pcs {
            Pcs::GprI64 { .. } | Pcs::SplitI64 { .. } | Pcs::Ignored64 => out.push("i64"),
            Pcs::GprI64Pair { .. } | Pcs::PtrFromPairLo { .. } | Pcs::ByValCopyPtr { .. } => {
                out.push("i64");
                out.push("i64");
            }
            Pcs::GprPtr32 { .. } | Pcs::Wreg { .. } => out.push("i32"),
            Pcs::StackArg { wide, .. } => out.push(if *wide { "i64" } else { "i32" }),
            Pcs::HiddenPtrReturn { .. } => {}
        }
    }
    if let Some(Pcs::HiddenPtrReturn { .. }) = sig.ret.as_ref() {
        out.push("i32");
    }
    out
}

/// A callback typedef's full wrapper synthesis info.
#[derive(Debug, Clone)]
pub struct CallbackSignature {
    /// Source-level name (`"Callback"`, `"LayoutCallback"`, ...).
    /// Used in error messages + the helper-IR comment block.
    pub kind: String,
    /// PCS placements for each wrapper arg, in source order. The
    /// wrapper's wasm-side parameter list is derived from these.
    pub args: Vec<Pcs>,
    /// PCS placement of the return value (`None` for void, `HiddenPtrReturn` for large aggregates).
    pub ret: Option<Pcs>,
}

/// Look up the wrapper signature for an `AzStartup_<name>` eventloop symbol, or `None`
/// to fall back to the callback-kind table (`dll/src/web/eventloop.rs` C ABI).
///
/// `u32` args use `W<n>` (`Pcs::Wreg`); `AzStartup_registerStateDeserializer(usize)` uses
/// `Pcs::GprI64` so the full 64-bit pointer survives through the JS wrapper.
pub fn signature_for_eventloop_fn(name: &str) -> Option<CallbackSignature> {
    // `wreg_arg(i)` / `garg64(i)` map arg `i` to X<i> (aarch64) or RCX/RDX/R8/R9 + stack (Win64).
    use pcs::{garg64, wreg_arg};
    let ret_w = || {
        Some(Pcs::Wreg {
            state_byte_offset: pcs::RET,
        })
    };
    match name {
        "AzStartup_alloc" => Some(CallbackSignature {
            kind: "AzStartup_alloc".to_string(),
            args: vec![wreg_arg(0)],
            ret: ret_w(),
        }),
        "AzStartup_free" => Some(CallbackSignature {
            kind: "AzStartup_free".to_string(),
            args: vec![wreg_arg(0), wreg_arg(1)],
            ret: None,
        }),
        // WEB-FONT-VIA-JS: AzStartup_setFallbackFont(ptr: u32, len: u32) -> ()
        "AzStartup_setFallbackFont" => Some(CallbackSignature {
            kind: "AzStartup_setFallbackFont".to_string(),
            args: vec![wreg_arg(0), wreg_arg(1)],
            ret: None,
        }),
        "AzStartup_init" => Some(CallbackSignature {
            kind: "AzStartup_init".to_string(),
            // (json_ptr: u32, json_len: u32) -> state_ptr: u32
            args: vec![wreg_arg(0), wreg_arg(1)],
            ret: ret_w(),
        }),
        "AzStartup_hydrate" => Some(CallbackSignature {
            kind: "AzStartup_hydrate".to_string(),
            // (type_id_lo: u32, type_id_hi: u32, data_ptr: u32,
            //  data_size: u32) -> refany_ptr: u32
            args: vec![wreg_arg(0), wreg_arg(1), wreg_arg(2), wreg_arg(3)],
            ret: ret_w(),
        }),
        "AzStartup_hydrateJson" => Some(CallbackSignature {
            kind: "AzStartup_hydrateJson".to_string(),
            // (state: u32, json_ptr: u32, json_len: u32) -> refany_ptr: u32
            args: vec![wreg_arg(0), wreg_arg(1), wreg_arg(2)],
            ret: ret_w(),
        }),
        "AzStartup_dispatchEvent" => Some(CallbackSignature {
            kind: "AzStartup_dispatchEvent".to_string(),
            // (state, kind, evt_ptr, evt_len, out_len_ptr) -> patches_ptr
            // Note: 5 args -- on Windows x64 the 5th is a guest-stack arg.
            args: vec![
                wreg_arg(0),
                wreg_arg(1),
                wreg_arg(2),
                wreg_arg(3),
                wreg_arg(4),
            ],
            ret: ret_w(),
        }),
        "AzStartup_registerStateDeserializer" => Some(CallbackSignature {
            kind: "AzStartup_registerStateDeserializer".to_string(),
            // (state: u32, fn_addr: u64) -> ()
            args: vec![wreg_arg(0), garg64(1)],
            ret: None,
        }),
        "AzStartup_buildLayoutInfo" => Some(CallbackSignature {
            kind: "AzStartup_buildLayoutInfo".to_string(),
            // (viewport_w: u32, viewport_h: u32, theme: u32) -> info_ptr: u32
            args: vec![wreg_arg(0), wreg_arg(1), wreg_arg(2)],
            ret: ret_w(),
        }),
        "AzStartup_setLayoutCbTableIdx" => Some(CallbackSignature {
            kind: "AzStartup_setLayoutCbTableIdx".to_string(),
            // (state: u32, idx: u32) -> ()
            args: vec![wreg_arg(0), wreg_arg(1)],
            ret: None,
        }),
        "AzStartup_setRefAny" => Some(CallbackSignature {
            kind: "AzStartup_setRefAny".to_string(),
            // (state: u32, refany_ptr: u32) -> ()
            args: vec![wreg_arg(0), wreg_arg(1)],
            ret: None,
        }),
        "AzStartup_initLayoutCache" => Some(CallbackSignature {
            kind: "AzStartup_initLayoutCache".to_string(),
            // (state: u32, viewport_w: u32, viewport_h: u32, theme: u32)
            // -> status: u32
            args: vec![wreg_arg(0), wreg_arg(1), wreg_arg(2), wreg_arg(3)],
            ret: ret_w(),
        }),
        "AzStartup_getCurrentDomPtr" | "AzStartup_getLastLayoutStatus" => Some(CallbackSignature {
            kind: name.to_string(),
            // (state: u32) -> u32
            args: vec![wreg_arg(0)],
            ret: ret_w(),
        }),
        "AzStartup_registerCbNode" => Some(CallbackSignature {
            kind: "AzStartup_registerCbNode".to_string(),
            // (state: u32, node_idx: u32) -> ()
            args: vec![wreg_arg(0), wreg_arg(1)],
            ret: None,
        }),
        // per-EventFilter dispatch: registerCbNode + the EVT_* kind.
        "AzStartup_registerCbNodeKind" => Some(CallbackSignature {
            kind: "AzStartup_registerCbNodeKind".to_string(),
            // (state: u32, node_idx: u32, kind: u32) -> ()
            args: vec![wreg_arg(0), wreg_arg(1), wreg_arg(2)],
            ret: None,
        }),
        "AzStartup_hitTest" => Some(CallbackSignature {
            kind: "AzStartup_hitTest".to_string(),
            // (state: u32, x_bits: u32, y_bits: u32) -> node_idx: u32
            args: vec![wreg_arg(0), wreg_arg(1), wreg_arg(2)],
            ret: ret_w(),
        }),
        "AzStartup_buildCounterPatch" => Some(CallbackSignature {
            kind: "AzStartup_buildCounterPatch".to_string(),
            // (out_buf: u32, out_buf_cap: u32, node_idx: u32,
            //  counter_value: u32) -> used_bytes: u32
            args: vec![wreg_arg(0), wreg_arg(1), wreg_arg(2), wreg_arg(3)],
            ret: ret_w(),
        }),
        "AzStartup_setModelPtr" | "AzStartup_setDisplayNode" => Some(CallbackSignature {
            kind: name.to_string(),
            // (state: u32, value: u32) -> ()
            args: vec![wreg_arg(0), wreg_arg(1)],
            ret: None,
        }),
        // Hydrate + getters (cascade + diff cross-check).
        "AzStartup_hydrateStyledDom"
        | "AzStartup_isStyledDomHydrated"
        | "AzStartup_getDomNodeCount"
        | "AzStartup_getStyledDomNodeCount"
        | "AzStartup_getStyledDomPtr"
        | "AzStartup_isLayoutSolved"
        | "AzStartup_getPositionedRectsLen"
        | "AzStartup_getPositionedRectsPtr" => Some(CallbackSignature {
            kind: name.to_string(),
            // (state_or_addr: u32) -> u32
            args: vec![wreg_arg(0)],
            ret: ret_w(),
        }),
        "AzStartup_solveLayout" | "AzStartup_solveLayoutReal" => Some(CallbackSignature {
            kind: name.to_string(),
            // (state: u32, viewport_w: u32, viewport_h: u32) -> u32
            args: vec![wreg_arg(0), wreg_arg(1), wreg_arg(2)],
            ret: ret_w(),
        }),
        // Relayout (state-only) + buildPatch (6 args).
        "AzStartup_relayout"
        | "AzStartup_getAutoVirtualizeThreshold"
        | "AzStartup_getCascadeProbe" => Some(CallbackSignature {
            kind: name.to_string(),
            args: vec![wreg_arg(0)],
            ret: ret_w(),
        }),
        // VirtualView setters (state, u32) -> ().
        "AzStartup_setAutoVirtualizeThreshold"
        | "AzStartup_setVirtualViewProvider"
        | "AzStartup_pokeLastLayout" => Some(CallbackSignature {
            kind: name.to_string(),
            args: vec![wreg_arg(0), wreg_arg(1)],
            ret: None,
        }),
        // B3 R4: requests the host answers.
        "AzStartup_setRequestEntries" => Some(CallbackSignature {
            kind: name.to_string(),
            // (state, answer_table_idx, pump_table_idx) -> ()
            args: vec![wreg_arg(0), wreg_arg(1), wreg_arg(2)],
            ret: None,
        }),
        "AzStartup_answer" => Some(CallbackSignature {
            kind: name.to_string(),
            // (state, request_id: u64, answer_ptr, answer_len, ok, out_len_ptr) -> patches_ptr
            // Note: 6 args -- on Windows x64 args 4+5 are guest-stack args.
            args: vec![
                wreg_arg(0),
                garg64(1),
                wreg_arg(2),
                wreg_arg(3),
                wreg_arg(4),
                wreg_arg(5),
            ],
            ret: ret_w(),
        }),
        "AzStartup_pump" => Some(CallbackSignature {
            kind: name.to_string(),
            // (state, out_len_ptr) -> patches_ptr
            args: vec![wreg_arg(0), wreg_arg(1)],
            ret: ret_w(),
        }),
        "AzStartup_getRequestStatus" => Some(CallbackSignature {
            kind: name.to_string(),
            // (state) -> status bits
            args: vec![wreg_arg(0)],
            ret: ret_w(),
        }),
        "AzStartup_buildPatch" => Some(CallbackSignature {
            kind: name.to_string(),
            // (out_buf, out_buf_cap, kind, node_idx, payload_ptr, payload_len) -> total_bytes
            // Note: 6 args -- on Windows x64 args 4+5 are guest-stack args.
            args: vec![
                wreg_arg(0),
                wreg_arg(1),
                wreg_arg(2),
                wreg_arg(3),
                wreg_arg(4),
                wreg_arg(5),
            ],
            ret: ret_w(),
        }),
        _ => None,
    }
}

/// Look up the wrapper signature for a callback typedef short name (without trailing `Type`).
/// Unrecognized names fall back to the `Callback` shape so new typedefs still lift, though
/// extra params (e.g. `CheckBoxOnToggle` bool, `NumberInput` i32) will not be mapped.
pub fn signature_for_callback_kind(kind: &str) -> CallbackSignature {
    // Extern "C" callback ABIs differ by target while JS-side wrapper signatures stay uniform:
    // - aarch64 (AAPCS64): 16B `AzRefAny` in X0:X1, >16B info structs by ptr, large `AzDom` sret in X8.
    // - Win64: aggregates >8B pass as hidden ptrs (`ByValCopyPtr` spills `(lo, hi)` to stack headroom),
    //   and sret takes RCX, shifting all real args one slot right.
    let canonical_callback = || CallbackSignature {
        kind: "Callback".to_string(),
        // `extern "C" fn(AzRefAny, AzCallbackInfo) -> AzUpdate`
        // JS side: (refany_lo: i64, refany_hi: i64, info_ptr: i32) -> i32
        #[cfg(target_arch = "aarch64")]
        args: vec![
            Pcs::GprI64Pair {
                lo_offset: pcs::ARG[0],
                hi_offset: pcs::ARG[1],
            },
            Pcs::GprPtr32 {
                state_byte_offset: pcs::ARG[2],
            },
        ],
        #[cfg(target_arch = "x86_64")]
        args: vec![
            // RCX = refany_ptr (dispatcher already passes the AzRefAny
            // pointer as `lo`; Win x64 wants that pointer in the reg).
            Pcs::PtrFromPairLo {
                state_byte_offset: pcs::ARG[0],
            },
            // RDX = info pointer (the cb's 2nd indirect arg).
            Pcs::GprPtr32 {
                state_byte_offset: pcs::ARG[1],
            },
        ],
        ret: Some(Pcs::Wreg {
            state_byte_offset: pcs::RET,
        }),
    };
    match kind {
        "Callback"
        | "ButtonOnClickCallback"
        | "TabOnClickCallback"
        | "TreeViewOnNodeClickCallback"
        | "DropDownOnChoiceChangeCallback"
        | "RibbonOnTabClickCallback" => canonical_callback(),
        "CheckBoxOnToggleCallback" => CallbackSignature {
            kind: "CheckBoxOnToggleCallback".to_string(),
            // ...same as Callback, plus a trailing `bool` arg.
            #[cfg(target_arch = "aarch64")]
            args: vec![
                Pcs::GprI64Pair {
                    lo_offset: pcs::ARG[0],
                    hi_offset: pcs::ARG[1],
                },
                Pcs::GprPtr32 {
                    state_byte_offset: pcs::ARG[2],
                },
                Pcs::Wreg {
                    state_byte_offset: pcs::ARG[3],
                },
            ],
            #[cfg(target_arch = "x86_64")]
            args: vec![
                Pcs::PtrFromPairLo {
                    state_byte_offset: pcs::ARG[0],
                },
                Pcs::GprPtr32 {
                    state_byte_offset: pcs::ARG[1],
                },
                Pcs::Wreg {
                    state_byte_offset: pcs::ARG[2],
                },
            ],
            ret: Some(Pcs::Wreg {
                state_byte_offset: pcs::RET,
            }),
        },
        "LayoutCallback" => CallbackSignature {
            kind: "LayoutCallback".to_string(),
            // `extern "C" fn(AzRefAny, AzLayoutCallbackInfo) -> AzDom`:
            // Wrapper appends `i32 out_ptr`, seeds sret (X8 on aarch64; RCX on Win64, shifting
            // refany to RDX and info to R8), and returns `i32 0`.
            #[cfg(target_arch = "aarch64")]
            args: vec![
                Pcs::GprI64Pair {
                    lo_offset: pcs::ARG[0],
                    hi_offset: pcs::ARG[1],
                },
                Pcs::GprPtr32 {
                    state_byte_offset: pcs::ARG[2],
                },
            ],
            #[cfg(target_arch = "x86_64")]
            args: vec![
                // sret takes RCX (ARG[0]) via HiddenPtrReturn below;
                // data → RDX (ARG[1]), info → R8 (ARG[2]).
                Pcs::PtrFromPairLo {
                    state_byte_offset: pcs::ARG[1],
                },
                Pcs::GprPtr32 {
                    state_byte_offset: pcs::ARG[2],
                },
            ],
            ret: Some(Pcs::HiddenPtrReturn {
                x8_offset: pcs::SRET,
            }),
        },
        // B3 R4: `AzRequest_hostAnswer(id: u64, msg: *const u8, len: usize, ok: u32) -> u32`,
        // reached from mini as `__az_call_indirect(idx, id, (len << 32) | msg, ok)`.
        "RequestHostAnswer" => CallbackSignature {
            kind: "RequestHostAnswer".to_string(),
            args: vec![
                Pcs::GprI64 {
                    state_byte_offset: pcs::ARG[0],
                },
                Pcs::SplitI64 {
                    lo_offset: pcs::ARG[1],
                    hi_offset: pcs::ARG[2],
                },
                Pcs::Wreg {
                    state_byte_offset: pcs::ARG[3],
                },
            ],
            ret: Some(Pcs::Wreg {
                state_byte_offset: pcs::RET,
            }),
        },
        // B3 R4: `AzRequest_pump(info: *const c_void) -> u32`, reached from mini as
        // `__az_call_indirect(idx, 0, 0, info)`: the two i64 are only there for the table type.
        "RequestPump" => CallbackSignature {
            kind: "RequestPump".to_string(),
            args: vec![
                Pcs::Ignored64,
                Pcs::Ignored64,
                Pcs::GprPtr32 {
                    state_byte_offset: pcs::ARG[0],
                },
            ],
            ret: Some(Pcs::Wreg {
                state_byte_offset: pcs::RET,
            }),
        },
        // B3 R5: `extern "C" fn(RefAny, CallbackInfo, RefAny) -> Update`. The pump calls a resume
        // through its module's indirect dispatcher (the lifted body), so this wrapper is only the
        // export of an extra root; it is still the true shape: data, info by pointer, result.
        "ResumeCallback" => CallbackSignature {
            kind: "ResumeCallback".to_string(),
            #[cfg(target_arch = "aarch64")]
            args: vec![
                Pcs::GprI64Pair {
                    lo_offset: pcs::ARG[0],
                    hi_offset: pcs::ARG[1],
                },
                Pcs::GprPtr32 {
                    state_byte_offset: pcs::ARG[2],
                },
                Pcs::GprI64Pair {
                    lo_offset: pcs::ARG[3],
                    hi_offset: pcs::ARG[4],
                },
            ],
            #[cfg(target_arch = "x86_64")]
            args: vec![
                Pcs::PtrFromPairLo {
                    state_byte_offset: pcs::ARG[0],
                },
                Pcs::GprPtr32 {
                    state_byte_offset: pcs::ARG[1],
                },
                Pcs::PtrFromPairLo {
                    state_byte_offset: pcs::ARG[2],
                },
            ],
            ret: Some(Pcs::Wreg {
                state_byte_offset: pcs::RET,
            }),
        },
        _ => {
            eprintln!(
                "[azul-web] callback kind {:?} not in signature_for_callback_kind() — falling \
                 back to canonical Callback shape; first two args + return will dispatch \
                 correctly but extra args + struct returns will be wrong",
                kind
            );
            canonical_callback()
        }
    }
}

/// Build LLVM IR parameter declarations and State-alloca prologue stores for `sig`.
///
/// For [`Pcs::HiddenPtrReturn`], appends `i32 %out_ptr` and zero-extends it into the
/// indirect-result slot (`X8` / `RCX`) so lifted sret writes target the caller's buffer.
fn emit_wrapper_args_and_prologue(sig: &CallbackSignature) -> (String, String) {
    let mut params: Vec<String> = Vec::new();
    let mut prologue = String::new();
    for (i, pcs) in sig.args.iter().enumerate() {
        match pcs {
            Pcs::GprI64 { state_byte_offset } => {
                params.push(format!("i64 %arg{}", i));
                prologue.push_str(&format!(
                    "  %arg{i}_p = getelementptr inbounds i8, ptr %state_buf, i64 {off}\n",
                    i = i,
                    off = state_byte_offset
                ));
                prologue.push_str(&format!(
                    "  store i64 %arg{i}, ptr %arg{i}_p, align 8\n",
                    i = i
                ));
            }
            Pcs::GprI64Pair {
                lo_offset,
                hi_offset,
            } => {
                params.push(format!("i64 %arg{}_lo", i));
                params.push(format!("i64 %arg{}_hi", i));
                prologue.push_str(&format!(
                    "  %arg{i}_lo_p = getelementptr inbounds i8, ptr %state_buf, i64 {lo}\n  \
                     %arg{i}_hi_p = getelementptr inbounds i8, ptr %state_buf, i64 {hi}\n  store \
                     i64 %arg{i}_lo, ptr %arg{i}_lo_p, align 8\n  store i64 %arg{i}_hi, ptr \
                     %arg{i}_hi_p, align 8\n",
                    i = i,
                    lo = lo_offset,
                    hi = hi_offset
                ));
            }
            Pcs::GprPtr32 { state_byte_offset } => {
                params.push(format!("i32 %arg{}", i));
                prologue.push_str(&format!(
                    "  %arg{i}_p = getelementptr inbounds i8, ptr %state_buf, i64 {off}\n  \
                     %arg{i}_i64 = zext i32 %arg{i} to i64\n  store i64 %arg{i}_i64, ptr \
                     %arg{i}_p, align 8\n",
                    i = i,
                    off = state_byte_offset
                ));
            }
            Pcs::Wreg { state_byte_offset } => {
                params.push(format!("i32 %arg{}", i));
                prologue.push_str(&format!(
                    "  %arg{i}_p = getelementptr inbounds i8, ptr %state_buf, i64 {off}\n  store \
                     i32 %arg{i}, ptr %arg{i}_p, align 4\n",
                    i = i,
                    off = state_byte_offset
                ));
            }
            // Windows x64: guest-stack arg (5th+). SP_entry points at
            // `%stack_buf + (STACK_BUF_SIZE − SP_HEADROOM)`, so the slot
            // at SP_entry+sp_disp is a compile-time stack_buf offset.
            Pcs::StackArg { sp_disp, wide } => {
                let buf_off = pcs::STACK_BUF_SIZE - pcs::SP_HEADROOM + sp_disp;
                if *wide {
                    params.push(format!("i64 %arg{}", i));
                    prologue.push_str(&format!(
                        "  %arg{i}_sp = getelementptr inbounds i8, ptr %stack_buf, i64 {off}\n  \
                         store i64 %arg{i}, ptr %arg{i}_sp, align 8\n",
                        i = i,
                        off = buf_off
                    ));
                } else {
                    params.push(format!("i32 %arg{}", i));
                    prologue.push_str(&format!(
                        "  %arg{i}_sp = getelementptr inbounds i8, ptr %stack_buf, i64 {off}\n  \
                         %arg{i}_sp64 = zext i32 %arg{i} to i64\n  store i64 %arg{i}_sp64, ptr \
                         %arg{i}_sp, align 8\n",
                        i = i,
                        off = buf_off
                    ));
                }
            }
            // Win64 already-indirect aggregate: store `lo` (struct ptr) directly and discard `hi`.
            Pcs::PtrFromPairLo { state_byte_offset } => {
                params.push(format!("i64 %arg{}_lo", i));
                params.push(format!("i64 %arg{}_hi", i));
                prologue.push_str(&format!(
                    "  ; PtrFromPairLo: lo is the AzRefAny pointer; pass it straight in\n  \
                     %arg{i}_pl_p = getelementptr inbounds i8, ptr %state_buf, i64 {off}\n  store \
                     i64 %arg{i}_lo, ptr %arg{i}_pl_p, align 8\n",
                    i = i,
                    off = state_byte_offset
                ));
            }
            // Win64 by-value aggregate: spill `(lo, hi)` into stack headroom and pass
            // its guest address (`%sp_int + headroom_disp`) in the arg register.
            Pcs::ByValCopyPtr {
                state_byte_offset,
                headroom_disp,
            } => {
                let buf_off = pcs::STACK_BUF_SIZE - pcs::SP_HEADROOM + headroom_disp;
                params.push(format!("i64 %arg{}_lo", i));
                params.push(format!("i64 %arg{}_hi", i));
                prologue.push_str(&format!(
                    "  ; ByValCopyPtr: spill {{lo,hi}} into headroom, pass guest addr in reg\n  \
                     %arg{i}_bv_lo = getelementptr inbounds i8, ptr %stack_buf, i64 {lo}\n  \
                     %arg{i}_bv_hi = getelementptr inbounds i8, ptr %stack_buf, i64 {hi}\n  store \
                     i64 %arg{i}_lo, ptr %arg{i}_bv_lo, align 8\n  store i64 %arg{i}_hi, ptr \
                     %arg{i}_bv_hi, align 8\n  %arg{i}_bv_addr = add i64 %sp_int, {disp}\n  \
                     %arg{i}_bv_reg = getelementptr inbounds i8, ptr %state_buf, i64 {reg}\n  \
                     store i64 %arg{i}_bv_addr, ptr %arg{i}_bv_reg, align 8\n",
                    i = i,
                    lo = buf_off,
                    hi = buf_off + 8,
                    disp = headroom_disp,
                    reg = state_byte_offset
                ));
            }
            // One i64 carrying two 32-bit args: low half → `lo_offset`, high half → `hi_offset`,
            // each zero-extended into its 64-bit register slot.
            Pcs::SplitI64 {
                lo_offset,
                hi_offset,
            } => {
                params.push(format!("i64 %arg{}", i));
                prologue.push_str(&format!(
                    "  ; SplitI64: low half and high half go to two argument registers\n  \
                     %arg{i}_lo32 = and i64 %arg{i}, 4294967295\n  %arg{i}_hi32 = lshr i64 \
                     %arg{i}, 32\n  %arg{i}_slo = getelementptr inbounds i8, ptr %state_buf, i64 \
                     {lo}\n  store i64 %arg{i}_lo32, ptr %arg{i}_slo, align 8\n  %arg{i}_shi = \
                     getelementptr inbounds i8, ptr %state_buf, i64 {hi}\n  store i64 \
                     %arg{i}_hi32, ptr %arg{i}_shi, align 8\n",
                    i = i,
                    lo = lo_offset,
                    hi = hi_offset
                ));
            }
            // Declared only, so the wrapper has its caller's wasm type; nothing is stored.
            Pcs::Ignored64 => {
                params.push(format!("i64 %arg{}", i));
            }
            // HiddenPtrReturn is only valid as `sig.ret`, not an arg —
            // ignore here; the trailing-arg emission below handles it.
            Pcs::HiddenPtrReturn { .. } => {
                eprintln!(
                    "[azul-web] BUG: Pcs::HiddenPtrReturn appeared in sig.args (only valid as \
                     sig.ret); skipping",
                );
            }
        }
    }
    // If the return uses a hidden destination pointer, append the
    // pointer as an extra `i32` arg AND seed State.X8 with it.
    if let Some(Pcs::HiddenPtrReturn { x8_offset }) = sig.ret.as_ref() {
        params.push("i32 %out_ptr".to_string());
        prologue.push_str(&format!(
            "  ; HiddenPtrReturn: store out_ptr → State.X8 (AAPCS64 IRL)\n  %out_ptr_i64 = zext \
             i32 %out_ptr to i64\n  %x8_p = getelementptr inbounds i8, ptr %state_buf, i64 \
             {off}\n  store i64 %out_ptr_i64, ptr %x8_p, align 8\n",
            off = x8_offset
        ));
    }
    (params.join(", "), prologue)
}

/// Build the LLVM IR return type and post-call return-read sequence for `sig.ret`.
/// [`Pcs::HiddenPtrReturn`] returns `i32 0` because the lifted body writes the struct
/// directly through the `out_ptr` destination slot.
fn emit_wrapper_return(sig: &CallbackSignature) -> (String, String) {
    match sig.ret.as_ref() {
        None => ("void".to_string(), String::from("  ret void\n")),
        Some(Pcs::Wreg { state_byte_offset }) => (
            "i32".to_string(),
            format!(
                "  %ret_p = getelementptr inbounds i8, ptr %state_buf, i64 {off}\n  %ret_w = load \
                 i32, ptr %ret_p, align 4\n  ret i32 %ret_w\n",
                off = state_byte_offset
            ),
        ),
        Some(Pcs::GprI64 { state_byte_offset }) => (
            "i64".to_string(),
            format!(
                "  %ret_p = getelementptr inbounds i8, ptr %state_buf, i64 {off}\n  %ret_x = load \
                 i64, ptr %ret_p, align 8\n  ret i64 %ret_x\n",
                off = state_byte_offset
            ),
        ),
        Some(Pcs::HiddenPtrReturn { .. }) => (
            "i32".to_string(),
            "  ; HiddenPtrReturn: body wrote the struct through X8 →\n  ; caller's destination \
             buffer. Return status=0 (ok).\n  ret i32 0\n"
                .to_string(),
        ),
        // Pair returns are not yet mapped; canonical `Callback` never reaches this arm.
        Some(other) => {
            eprintln!(
                "[azul-web] callback return PCS {:?} not yet wired — defaulting to i32 scalar-ret \
                 slot",
                other
            );
            (
                "i32".to_string(),
                format!(
                    "  %ret_p = getelementptr inbounds i8, ptr %state_buf, i64 {}\n  %ret_w = \
                     load i32, ptr %ret_p, align 4\n  ret i32 %ret_w\n",
                    pcs::RET
                ),
            )
        }
    }
}

/// remill-backed transpiler. Holds the resolved tool paths so each
/// lift call doesn't redo discovery.
pub struct RemillTranspiler {
    /// Resolved path to `remill-lift-17`. `None` when the binary
    /// isn't discoverable; lift methods return an error in that case.
    remill_lift: Option<PathBuf>,
    /// Resolved path to LLVM `llc` (must understand `wasm32` target).
    llc: Option<PathBuf>,
    /// Resolved path to LLVM `opt` (IR cleanup and optimization pass).
    opt: Option<PathBuf>,
    /// Resolved path to LLVM `llvm-link` (merges lifted IR and helper IR).
    llvm_link: Option<PathBuf>,
    /// Resolved path to `wasm-ld` (ships with `lld`, not `llvm`).
    wasm_ld: Option<PathBuf>,
    /// Output scratch directory; defaults to
    /// `$TMPDIR/azul-web-transpiler-<pid>`. Created on first lift call.
    scratch_dir: PathBuf,
    /// Per-`(canonical_addr, export_as)` cache of produced `.o` files so shared transitive
    /// dependencies lift once; keyed with `export_as` because roots export `callback` while
    /// dependencies export `__az_dep_<addr>`.
    object_cache: std::sync::Mutex<std::collections::HashMap<(usize, String), PathBuf>>,
    /// The environment of the lift, read once by `run_web` ([`WebLiftSettings`]): the tool
    /// overrides, the caches, the IR passes and the tracers below are all fields of it, so no
    /// stage of the pipeline asks the process.
    settings: WebLiftSettings,
    /// Fingerprint of the `remill-lift-17` binary (the engine), folded into the cache keys so an
    /// engine change invalidates them. Computed once, in [`RemillTranspiler::new`]; `0` when the
    /// binary cannot be stat'd.
    engine_fingerprint: u64,
}

impl RemillTranspiler {
    /// Construct a transpiler configured by `settings`.
    /// When `settings.keep_scratch` (`AZ_REMILL_KEEP_SCRATCH=1`) is false, per-function
    /// intermediate files are deleted on drop.
    pub fn new(settings: WebLiftSettings) -> Self {
        let scratch_dir = settings
            .temp_dir
            .join(format!("azul-web-transpiler-{}", std::process::id()));
        Self {
            remill_lift: discover_remill_lift(&settings),
            llc: discover_llc(&settings),
            opt: discover_opt(&settings),
            llvm_link: discover_llvm_link(&settings),
            wasm_ld: discover_wasm_ld(&settings),
            scratch_dir,
            object_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            engine_fingerprint: engine_fingerprint(&settings),
            settings,
        }
    }

    /// Select the in-process remill+LLVM+LLD pipeline (`AZ_NATIVE_REMILL=1`, requires
    /// `web-transpiler-static`) instead of the subprocess tool chain.
    ///
    /// Off by default: `compile_to_wasm32_obj` merges the full ~1607-fn graph into one module
    /// for `opt -O2` (~7 min, 1.35 GB peak vs ~2.4 min subprocess) and miscompiles cascade
    /// structs due to host/wasm32 datalayout mismatches until per-function sharding lands.
    fn use_native_remill(&self) -> bool {
        cfg!(feature = "web-transpiler-static") && self.settings.native_remill
    }

    /// Return the full toolchain or a structured TranspileError naming
    /// the first missing binary.
    fn tools(&self, fn_name: &str) -> Result<Tools<'_>, TranspileError> {
        let remill_lift = self.remill_lift.as_deref().ok_or_else(|| TranspileError {
            fn_name: fn_name.to_string(),
            reason: "remill-lift-17 not found — set $REMILL_LIFT_BIN or run \
                     scripts/build_remill.sh"
                .into(),
        })?;
        let llc = self.llc.as_deref().ok_or_else(|| TranspileError {
            fn_name: fn_name.to_string(),
            reason: "llc not found — set $LLC or install LLVM 21".into(),
        })?;
        let wasm_ld = self.wasm_ld.as_deref().ok_or_else(|| TranspileError {
            fn_name: fn_name.to_string(),
            reason: "wasm-ld not found — set $WASM_LD or install lld 21".into(),
        })?;
        Ok(Tools {
            remill_lift,
            llc,
            wasm_ld,
        })
    }

    /// Lift and compile a single function to a wasm32 `.o` file via `llc`.
    ///
    /// `lift_addr` must be unique across objects linked together because remill emits
    /// `@sub_<lift_addr_hex>` and duplicate symbols fail `wasm-ld`.
    fn produce_object_for(
        &self,
        fn_name: &str,
        fn_addr: usize,
        fn_size: usize,
        sig: &CallbackSignature,
        export_as: &str,
        lift_addr: u64,
    ) -> Result<PathBuf, TranspileError> {
        let raw_lifted_ir = self.lift_fn(fn_name, fn_addr, fn_size, lift_addr)?;
        self.produce_object_from_lifted_ir(
            fn_name,
            fn_addr,
            lift_addr,
            sig,
            export_as,
            &raw_lifted_ir,
        )
    }

    /// Synthesize a no-op `Leaf` `.o` stub when remill fails to lift a function, so one
    /// unliftable function does not drop an entire bundle (e.g., all `AzStartup_*` exports).
    /// Emits `sub_<lift_addr>` returning 0 with no externs; callers log the fallback.
    fn produce_leaf_stub_object(
        &self,
        fn_name: &str,
        fn_addr: usize,
        sig: &CallbackSignature,
        export_as: &str,
        lift_addr: u64,
    ) -> Result<PathBuf, TranspileError> {
        // `rewrite_sub_names_to_canonical` renames `sub_<lift_addr_hex>` to the canonical
        // symbol expected by callers; `retarget_to_wasm32` replaces the placeholder target lines.
        let stub_ir = format!(
            "; azul-web TRAP stub for {fn_name} (real lift unavailable — remill/llc \
             crashed)\ntarget datalayout = \"e-m:w-i64:64-f80:128-n8:16:32:64-S128\"\ntarget \
             triple = \"x86_64-unknown-windows-msvc-coff\"\ndefine ptr @sub_{lift_hex}(ptr \
             noalias %state, i64 %pc, ptr noalias %memory) {{\n  %rp = getelementptr inbounds i8, \
             ptr %state, i64 {ret_off}\n  store i64 0, ptr %rp, align 8\n  store volatile i64 \
             {lift_dec}, ptr inttoptr (i64 262216 to ptr), align 8\n  unreachable\n}}\n",
            fn_name = fn_name,
            lift_hex = format!("{:x}", lift_addr),
            lift_dec = lift_addr,
            ret_off = pcs::RET,
        );
        self.produce_object_from_lifted_ir(fn_name, fn_addr, lift_addr, sig, export_as, &stub_ir)
    }

    /// Lift a single function to raw remill IR (`@sub_<lift_addr_hex>` plus branch externs).
    /// Batched callers use `native_remill::lift_batch` directly to share `LoadArchSemantics`.
    fn lift_fn(
        &self,
        fn_name: &str,
        fn_addr: usize,
        fn_size: usize,
        lift_addr: u64,
    ) -> Result<String, TranspileError> {
        let use_native = self.use_native_remill();
        std::fs::create_dir_all(&self.scratch_dir).map_err(|e| TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!("scratch dir: {e}"),
        })?;
        // SAFETY: caller asserts (fn_addr, fn_size) cover live .text
        // bytes (typically derived from the SymbolTable's exact
        // `next_symbol_addr - this_addr` slice).
        let mut bytes: Vec<u8> =
            unsafe { std::slice::from_raw_parts(fn_addr as *const u8, fn_size).to_vec() };
        rewrite_guest_pre_lift(&mut bytes);
        // Win64: rewrite IAT indirect calls to direct calls before lifting so cross-image
        // callees get enqueued; requires live `fn_addr` to read bound IAT slots.
        #[cfg(target_arch = "x86_64")]
        x86_scan::rewrite_iat_calls(&mut bytes, fn_addr, lift_addr);
        let arch_tag = host_arch_tag().ok_or_else(|| TranspileError {
            fn_name: fn_name.to_string(),
            reason: "unsupported host architecture for remill (need aarch64 or x86_64)".into(),
        })?;
        let stem = sanitize_filename(fn_name);
        let lifted_ir_path = self.scratch_dir.join(format!("{}.lifted.ll", stem));
        // Opt-in exact-bytes IR cache (`AZ_LIFT_CACHE=1`, subprocess path only).
        // Off by default because the key hashes post-rewrite machine bytes, `lift_addr`, and
        // `LIFT_CACHE_VERSION` without capturing LLVM/azul source revisions.
        let cache_path = if !use_native && self.settings.lift_cache {
            Some(lift_cache_path(
                &self.settings,
                self.engine_fingerprint,
                &bytes,
                lift_addr,
            ))
        } else {
            None
        };
        // Relocation-canonical cache (checked before exact-bytes): survives rebuilds/rebases
        // via manifest-driven address translation; falls through on any translation failure.
        #[cfg(target_arch = "x86_64")]
        let reloc_canon = if cache_path.is_some() {
            reloc_canonicalize(&bytes, lift_addr, fn_addr, symbol_table::get())
        } else {
            None
        };
        #[cfg(target_arch = "x86_64")]
        if let Some(ref rc) = reloc_canon {
            let (irp, mp) = reloc_cache_paths(&self.settings, self.engine_fingerprint, rc, fn_size);
            if let (Ok(ir), Ok(man)) = (std::fs::read_to_string(&irp), std::fs::read_to_string(&mp))
            {
                if let Some(translated) =
                    reloc_translate(&ir, &man, lift_addr, &bytes, fn_addr, symbol_table::get())
                {
                    // `AZ_RELOC_VERIFY=1`: debug self-check that lifts fresh and byte-compares
                    // against the translated IR, logging any divergence and returning the fresh IR.
                    if self.settings.reloc_verify {
                        // fall through to the fresh lift below, then compare
                        let fresh = self.lift_fn_fresh(
                            fn_name,
                            fn_addr,
                            &bytes,
                            lift_addr,
                            &lifted_ir_path,
                        )?;
                        if fresh != translated {
                            let mut shown = 0;
                            for (a, b) in fresh.lines().zip(translated.lines()) {
                                if a != b && shown < 6 {
                                    eprintln!("[azul-web][reloc-verify]   fresh: {a}");
                                    eprintln!("[azul-web][reloc-verify]   trans: {b}");
                                    shown += 1;
                                }
                            }
                            eprintln!(
                                "[azul-web][reloc-verify] ✗ DIVERGENCE in {fn_name} ({} differing \
                                 line(s) shown) — using the fresh lift; bad template deleted",
                                shown,
                            );
                            // Self-heal: a diverging template must never be
                            // served again; the next cold pass re-stores it
                            // with the current (fixed) classifier.
                            let _ = std::fs::remove_file(&irp);
                            let _ = std::fs::remove_file(&mp);
                            RELOC_VERIFY_FAILS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        } else {
                            RELOC_VERIFY_OKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                        preflight_scan(fn_name, &fresh, count_ud2_pairs(&bytes));
                        return Ok(fresh);
                    }
                    RELOC_CACHE_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let _ = std::fs::write(&lifted_ir_path, &translated);
                    preflight_scan(fn_name, &translated, count_ud2_pairs(&bytes));
                    return Ok(translated);
                }
            }
        }
        if let Some(ref cp) = cache_path {
            if let Ok(ir) = std::fs::read_to_string(cp) {
                // Mirror into scratch so downstream stem-based reads work.
                let _ = std::fs::write(&lifted_ir_path, &ir);
                preflight_scan(fn_name, &ir, count_ud2_pairs(&bytes));
                return Ok(ir);
            }
        }
        if use_native {
            #[cfg(feature = "web-transpiler-static")]
            {
                let ir = super::native_remill::lift(arch_tag, host_os_tag(), lift_addr, &bytes)
                    .map_err(|e| TranspileError {
                        fn_name: fn_name.to_string(),
                        reason: format!("native lift: {}", e),
                    })?;
                std::fs::write(&lifted_ir_path, &ir).map_err(|e| TranspileError {
                    fn_name: fn_name.to_string(),
                    reason: format!("write lifted IR: {e}"),
                })?;
                preflight_scan(fn_name, &ir, count_ud2_pairs(&bytes));
                return Ok(ir);
            }
            #[cfg(not(feature = "web-transpiler-static"))]
            unreachable!("use_native_remill() returns false without the feature");
        }
        let _ = arch_tag; // host arch validated above; the helper re-derives it
                          // Counted here, not in lift_fn_fresh: the v6 probe lift at store time
                          // would otherwise double every "fresh lift" in the telemetry.
        RELOC_CACHE_LIFTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ir = self.lift_fn_fresh(fn_name, fn_addr, &bytes, lift_addr, &lifted_ir_path)?;
        // Store the freshly-lifted IR in the on-disk cache for future runs.
        if let Some(ref cp) = cache_path {
            if let Some(parent) = cp.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(cp, &ir);
        }
        // Also populate the relocation-canonical cache using a second probe lift at another
        // address so address-derived tokens are identified by diffing without heuristics.
        #[cfg(target_arch = "x86_64")]
        if let Some(ref rc) = reloc_canon {
            let probe_addr = lift_addr.wrapping_add(0x4000_0000);
            let probe_path = self.scratch_dir.join(format!("{}.probe.ll", stem));
            if let Ok(probe_ir) =
                self.lift_fn_fresh(fn_name, fn_addr, &bytes, probe_addr, &probe_path)
            {
                let _ = std::fs::remove_file(&probe_path);
                if let Some(manifest) = reloc_templateize(
                    &ir,
                    &probe_ir,
                    lift_addr,
                    probe_addr,
                    bytes.len(),
                    fn_addr,
                    symbol_table::get(),
                ) {
                    let (irp, mp) =
                        reloc_cache_paths(&self.settings, self.engine_fingerprint, rc, fn_size);
                    if let Some(parent) = irp.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&irp, &ir);
                    let _ = std::fs::write(&mp, manifest);
                }
            }
        }
        preflight_scan(fn_name, &ir, count_ud2_pairs(&bytes));
        Ok(ir)
    }

    /// Invoke `remill-lift-17` directly without caching or preflight (used by `AZ_RELOC_VERIFY`).
    fn lift_fn_fresh(
        &self,
        fn_name: &str,
        fn_addr: usize,
        bytes: &[u8],
        lift_addr: u64,
        lifted_ir_path: &Path,
    ) -> Result<String, TranspileError> {
        let arch_tag = host_arch_tag().ok_or_else(|| TranspileError {
            fn_name: fn_name.to_string(),
            reason: "unsupported host architecture for remill (need aarch64 or x86_64)".into(),
        })?;
        let tools = self.tools(fn_name)?;
        let hex = bytes_to_hex(bytes);
        let addr_s = format!("0x{:x}", lift_addr);
        let lift_out = lifted_ir_path
            .to_str()
            .expect("scratch path is utf-8")
            .to_string();
        // Supply adrp-referenced `.rodata` jump tables at synth addresses so devirtualization
        // recovers exact switch arms instead of falling back to a window sweep.
        let extra_data = build_extra_data(bytes, fn_addr, lift_addr);
        let mut args: Vec<&str> = vec![
            "--arch",
            arch_tag,
            "--os",
            host_os_tag(),
            "--address",
            &addr_s,
            "--entry_address",
            &addr_s,
            "--bytes",
            &hex,
            "--ir_out",
            &lift_out,
        ];
        if !extra_data.is_empty() {
            args.push("--extra_data");
            args.push(&extra_data);
        }
        run_tool(tools.remill_lift, &args, fn_name, &self.settings.temp_dir)?;
        let ir = std::fs::read_to_string(lifted_ir_path).map_err(|e| TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!("read lifted IR: {e}"),
        })?;
        // x87 -> double before anything downstream sees the IR (llc asserts
        // on fp80 memory ops). The on-disk copy is rewritten too so scratch
        // artifacts and cache templates match what actually compiles.
        match demote_x86_fp80(&ir) {
            Some(demoted) => {
                eprintln!(
                    "[azul-web]   x87 demotion: {} — x86_fp80 -> double (wasm has no 80-bit float)",
                    fn_name,
                );
                let _ = std::fs::write(lifted_ir_path, &demoted);
                Ok(demoted)
            }
            None => Ok(ir),
        }
    }

    /// Rewrite lifted IR symbols, emit the helper wrapper/stubs module, and compile both
    /// to a wasm32 `.o` file.
    fn produce_object_from_lifted_ir(
        &self,
        fn_name: &str,
        fn_addr: usize,
        lift_addr: u64,
        sig: &CallbackSignature,
        export_as: &str,
        raw_lifted_ir: &str,
    ) -> Result<PathBuf, TranspileError> {
        let use_native = self.use_native_remill();
        let tools = if use_native {
            None
        } else {
            Some(self.tools(fn_name)?)
        };
        std::fs::create_dir_all(&self.scratch_dir).map_err(|e| TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!("scratch dir: {e}"),
        })?;
        // Stem scratch paths on `export_as` rather than `fn_name` because distinct canonical
        // addresses (e.g. monomorphized generics) can share one symbol name and otherwise overwrite
        // each other's `.o` files.
        let stem = sanitize_filename(export_as);
        // Stash the raw lifted IR for debugging (key on fn_name + addr
        // so the dump is identifiable in scratch listings).
        let _ = std::fs::write(
            self.scratch_dir.join(format!(
                "{}_{:x}.lifted.ll",
                sanitize_filename(fn_name),
                fn_addr
            )),
            raw_lifted_ir,
        );

        // Post-lift pipeline:
        // 1. Mark `sub_<entry>` `alwaysinline` so `opt -O2` can inline it and SROA can dissolve `%struct.State`.
        // 2. Emit helper IR (`__remill_*` intrinsics + wrapper prologue/epilogue).
        // 3. Link (`llvm-link`), optimize (`opt -O2`, typically 50-80% wasm size drop), and emit `.o` (`llc`).

        // Rewrite `@sub_<hex>[.N]` tokens to canonical post-PLT/tail-shim addresses so
        // call sites match callee definitions, then deduplicate any repeated `declare` lines
        // before `llvm-link`.
        let lifted_ir = match symbol_table::get() {
            Some(table) => {
                let rewritten =
                    rewrite_sub_names_to_canonical(raw_lifted_ir, table, fn_addr, lift_addr);
                dedup_sub_declares(&rewritten)
            }
            None => raw_lifted_ir.to_string(),
        };
        // Tag State/alloca accesses with host alias-scope metadata so ScopedAA proves
        // non-aliasing against guest `inttoptr` accesses and allows State-alloca SROA.
        let lifted_ir = tag_state_accesses(&lifted_ir, &self.settings);

        // Retarget the IR header to wasm32 before `opt`/`llc`: running SROA/InstCombine under
        // the host AArch64 datalayout produces 64-bit pointer arithmetic and `(i64, ...)` State
        // parameters, breaking cross-function State propagation and sret writes.
        let lifted_ir = retarget_to_wasm32(&lifted_ir);
        // Strip `noalias` from `sub_*` args so cross-function AA does not miscompile
        // const-pool reads when any lifted function takes `&mut T`.
        let lifted_ir = strip_noalias_from_sub_args(&lifted_ir);

        // Look up the entry's canonical synthetic address for `inject_alwaysinline`, falling back
        // to image rebases for synthesized entries not in `by_addr` so wrapper and body match.
        let canonical_entry_addr = symbol_table::get()
            .and_then(|t| {
                t.lookup(fn_addr)
                    .map(|e| {
                        t.resolve_synth(e.synthetic_addr)
                            .unwrap_or(e.synthetic_addr)
                    })
                    .or_else(|| t.native_to_synth(fn_addr))
            })
            .unwrap_or(fn_addr) as u64;

        // Skip `alwaysinline` on `AzStartup_*` and `AzBoundary_*` roots:
        // - Eventloop (`AzStartup_*`): inlining lets `opt -O2` see a non-escaping State alloca
        //   and eliminate resolve+call chains despite volatile anti-DCE sinks.
        // - Boundary (`AzBoundary_*`): shards export raw `sub_<canonical_hex>`; inlining into the
        //   wrapper lets `--gc-sections` strip the wrapper and drop the exported body.
        // `contains("AzBoundary_")` covers both `AzBoundary_<hex>` and `__az_dep_AzBoundary_<hex>`.
        let patched_ir = if export_as.starts_with("AzStartup_") || export_as.contains("AzBoundary_")
        {
            lifted_ir.clone()
        } else {
            inject_alwaysinline(&lifted_ir, canonical_entry_addr)
        };
        let patched_ir_path = self.scratch_dir.join(format!("{}.patched.ll", stem));
        std::fs::write(&patched_ir_path, &patched_ir).map_err(|e| TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!("write patched IR: {e}"),
        })?;

        // Emit helper IR for each external `declare ptr @sub_<hex>` (now in canonical synthetic
        // address space, looked up via linear scan over synth entries) according to its
        // `SymbolTable` classification.
        let branch_sym_names = parse_extern_sub_declares(&lifted_ir);
        let mut resolved_branches: Vec<ResolvedBranchExtern> =
            Vec::with_capacity(branch_sym_names.len());
        for sym_name in &branch_sym_names {
            let synth_addr = parse_sub_hex_as_addr(sym_name).unwrap_or(0);
            let classification = symbol_table::get()
                .and_then(|t| t.lookup_by_synth(synth_addr))
                .map(|e| e.classification);
            eprintln!(
                "[azul-web]   intercept: {} → synth=0x{:x} class={:?}",
                sym_name, synth_addr, classification,
            );
            resolved_branches.push(ResolvedBranchExtern {
                sym_name: sym_name.clone(),
                classification,
            });
        }
        // Use the canonical entry address (not `lift_addr`, which may be synthetic `0x100000000`)
        // so helper calls match the rewritten `define ptr @sub_<canonical_entry_addr_hex>`.
        let helper_ir = emit_helper_ir(canonical_entry_addr, sig, &resolved_branches, export_as);
        // Tag wrapper and allocator stub host accesses with host alias-scope metadata;
        // guest memory intrinsics already carry guest metadata from emission.
        let helper_ir = tag_state_accesses(&helper_ir, &self.settings);
        let helper_ir_path = self.scratch_dir.join(format!("{}.helper.ll", stem));
        std::fs::write(&helper_ir_path, &helper_ir).map_err(|e| TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!("write helper IR: {e}"),
        })?;

        // Compile patched IR + helper IR to a wasm32 `.o` via in-process LLVM (`AZ_NATIVE_REMILL=1`)
        // or subprocess `llvm-link` -> `opt -O2` -> `llc`.
        let obj_path = self.scratch_dir.join(format!("{}.o", stem));
        // Reuse cached `.o` when `(patched_ir, helper_ir)` is byte-identical across walks.
        let obj_cache_file = obj_cache_path(
            &self.settings,
            self.engine_fingerprint,
            &patched_ir,
            &helper_ir,
            fn_name,
            &stem,
            use_native,
        );
        if let Some(cp) = obj_cache_file.as_deref() {
            if cp.exists() && std::fs::copy(cp, &obj_path).is_ok() {
                return Ok(obj_path);
            }
        }
        if use_native {
            #[cfg(feature = "web-transpiler-static")]
            {
                // Link modules via `llvm::Linker::linkInModule` rather than text concatenation
                // so cross-module `__remill_*` attribute differences merge cleanly.
                let obj_bytes = super::native_remill::compile_to_wasm32_obj(&[
                    patched_ir.as_str(),
                    helper_ir.as_str(),
                ])
                .map_err(|e| TranspileError {
                    fn_name: fn_name.to_string(),
                    reason: format!("native compile: {}", e),
                })?;
                std::fs::write(&obj_path, &obj_bytes).map_err(|e| TranspileError {
                    fn_name: fn_name.to_string(),
                    reason: format!("write obj: {e}"),
                })?;
            }
        } else {
            let tools = tools
                .as_ref()
                .expect("tools required for subprocess compile");
            let linked_ir_path = self.scratch_dir.join(format!("{}.linked.ll", stem));
            let llvm_link = self.llvm_link.as_deref().ok_or_else(|| TranspileError {
                fn_name: fn_name.to_string(),
                reason: "llvm-link not found — set $LLVM_LINK or install LLVM 21".into(),
            })?;
            run_tool(
                llvm_link,
                &[
                    "-S",
                    patched_ir_path.to_str().expect("scratch path is utf-8"),
                    helper_ir_path.to_str().expect("scratch path is utf-8"),
                    "-o",
                    linked_ir_path.to_str().expect("scratch path is utf-8"),
                ],
                fn_name,
                &self.settings.temp_dir,
            )?;

            // Strip remill's `!alias.scope`/`!noalias` before `opt` (`AZ_KEEP_ALIAS_SCOPE=1` disables):
            // on wasm, State and guest memory share one 32-bit linear address space, so disjoint
            // register/memory scopes are unsound and let EarlyCSE forward non-volatile register loads
            // across volatile guest stores (clobbering fat pointers and sret structs).
            if !self.settings.keep_alias_scope {
                if let Ok(ir) = std::fs::read_to_string(&linked_ir_path) {
                    let (stripped, n) = strip_alias_scope_metadata(&ir);
                    if n > 0 {
                        let _ = std::fs::write(&linked_ir_path, &stripped);
                    }
                }
            }

            let opt_ir_path = self.scratch_dir.join(format!("{}.opt.ll", stem));
            let opt = self.opt.as_deref().ok_or_else(|| TranspileError {
                fn_name: fn_name.to_string(),
                reason: "opt not found — set $LLVM_OPT or install LLVM 21".into(),
            })?;
            {
                let mut opt_args: Vec<String> =
                    vec![opt_flag_for(&self.settings, fn_name).to_string()];
                if let Some(bisect) = opt_bisect_arg(&self.settings, fn_name) {
                    opt_args.push(bisect);
                }
                opt_args.push("-S".to_string());
                opt_args.push(
                    linked_ir_path
                        .to_str()
                        .expect("scratch path is utf-8")
                        .to_string(),
                );
                opt_args.push("-o".to_string());
                opt_args.push(
                    opt_ir_path
                        .to_str()
                        .expect("scratch path is utf-8")
                        .to_string(),
                );
                let arg_refs: Vec<&str> = opt_args.iter().map(|s| s.as_str()).collect();
                run_tool(opt, &arg_refs, fn_name, &self.settings.temp_dir)?;
            }

            // Enforce SP and callee-saved register preservation around lifted `call sub_<hex>`
            // sites (`AZ_NO_FIX_SP=1` disables) for callees whose lifted epilogue drops `add sp, #N`.
            if !self.settings.no_fix_sp {
                if let Ok(opt_ir) = std::fs::read_to_string(&opt_ir_path) {
                    let (fixed, n) = enforce_sp_preservation(&opt_ir, &self.settings);
                    if n > 0 {
                        let _ = std::fs::write(&opt_ir_path, &fixed);
                    }
                }
            }

            // `AZ_WRITE_TRACE=<stem>|ALL`: log post-opt `store volatile i64` guest writes
            // `(ptr, val)` to ring `0xD0000` (counter `0xCFFF0`).
            if let Some(target) = self.settings.write_trace.as_deref() {
                let matched = target == "ALL"
                    || target
                        .split(',')
                        .any(|s| !s.is_empty() && (fn_name.contains(s) || stem.contains(s)));
                if matched {
                    if let Ok(opt_ir) = std::fs::read_to_string(&opt_ir_path) {
                        let (traced, n) = instrument_guest_writes(&opt_ir);
                        if n > 0 {
                            let _ = std::fs::write(&opt_ir_path, &traced);
                            eprintln!(
                                "[azul-web] AZ_WRITE_TRACE: traced {} volatile-i64 guest-writes \
                                 in {}",
                                n, stem
                            );
                        }
                    }
                }
            }
            // `AZ_READ_TRACE=<stem>|ALL`: log post-opt `load volatile double` guest-read
            // addresses to ring `0xE0000` (counter `0xDFFF0`).
            if let Some(target) = self.settings.read_trace.as_deref() {
                let matched = target == "ALL"
                    || target
                        .split(',')
                        .any(|s| !s.is_empty() && (fn_name.contains(s) || stem.contains(s)));
                if matched {
                    if let Ok(opt_ir) = std::fs::read_to_string(&opt_ir_path) {
                        let (traced, n) = instrument_guest_double_reads(&opt_ir);
                        if n > 0 {
                            let _ = std::fs::write(&opt_ir_path, &traced);
                            eprintln!(
                                "[azul-web] AZ_READ_TRACE: traced {} volatile-double guest-reads \
                                 in {}",
                                n, stem
                            );
                        }
                    }
                }
            }
            // `AZ_REG_TRACE=<fn-stem>`: log watched guest GPR stores (`ptr %X<n>` / `%SP`)
            // to ring `0xF0000` (counter `0xEFFF0`, 8B slots: `reg_id@0`, `val_lo32@4`).
            if let Some(target) = self.settings.reg_trace.as_deref() {
                let matched = target == "ALL"
                    || target
                        .split(',')
                        .any(|s| !s.is_empty() && (fn_name.contains(s) || stem.contains(s)));
                if matched {
                    if let Ok(opt_ir) = std::fs::read_to_string(&opt_ir_path) {
                        let (traced, n) = instrument_reg_stores(&opt_ir, &self.settings);
                        if n > 0 {
                            let _ = std::fs::write(&opt_ir_path, &traced);
                            eprintln!(
                                "[azul-web] AZ_REG_TRACE: traced {} GPR stores in {}",
                                n, stem
                            );
                        }
                    }
                }
            }

            // Convert empty infinite self-loops (`LABEL:` -> `br label %LABEL`) to `unreachable`
            // (`AZ_NO_TRAP_SELFLOOP=1` disables) so abort/folded-unreachable paths trap instead of hanging.
            // `AZ_LOG_SELFLOOP_VAL=<stem>|ALL` logs each branch condition value to `0x40078` beforehand.
            if let Some(target) = self.settings.log_selfloop_val.as_deref() {
                let matched = target == "ALL"
                    || target
                        .split(',')
                        .any(|s| !s.is_empty() && (fn_name.contains(s) || stem.contains(s)));
                if matched {
                    if let Ok(opt_ir) = std::fs::read_to_string(&opt_ir_path) {
                        let (logged, n) = inject_selfloop_value_log(&opt_ir);
                        if n > 0 {
                            let _ = std::fs::write(&opt_ir_path, &logged);
                            eprintln!(
                                "[azul-web] M12.7: logged {} self-loop routing values in {}",
                                n, stem
                            );
                        }
                    }
                }
            }
            if !self.settings.no_trap_selfloop {
                if let Ok(opt_ir) = std::fs::read_to_string(&opt_ir_path) {
                    let (fixed, n) = rewrite_empty_self_loops(&opt_ir);
                    if n > 0 {
                        let _ = std::fs::write(&opt_ir_path, &fixed);
                    }
                }
            }

            // `AZ_LOG_STORES`: instrument post-opt stores for matching stems (see `inject_store_logging`).
            if let Some(target) = self.settings.log_stores.as_deref() {
                let is_wrapper =
                    export_as.starts_with("AzStartup_") || export_as.contains("AzBoundary_");
                let matched = if target == "ALL" {
                    !is_wrapper
                } else {
                    target
                        .split(',')
                        .any(|s| !s.is_empty() && (fn_name.contains(s) || stem.contains(s)))
                };
                if matched {
                    // deptag = low 32 bits of the dep's runtime addr (the hex
                    // suffix of `__az_dep_<hex>`); 0 for non-dep export names.
                    let deptag = export_as
                        .rsplit('_')
                        .next()
                        .and_then(|h| u64::from_str_radix(h, 16).ok())
                        .map(|v| v as u32)
                        .unwrap_or(0);
                    if let Ok(opt_ir) = std::fs::read_to_string(&opt_ir_path) {
                        let (instrumented, n) =
                            inject_store_logging(&opt_ir, deptag, &self.settings);
                        let _ = std::fs::write(&opt_ir_path, &instrumented);
                        let _ = std::fs::write(
                            self.scratch_dir.join(format!("{}.instr.ll", stem)),
                            &instrumented,
                        );
                        eprintln!(
                            "[azul-web] M12.5y: instrumented {} stores in {} (deptag=0x{:x})",
                            n, stem, deptag
                        );
                    }
                }
            }

            // `AZ_TAG_UNREACHABLE`: tag each post-opt `unreachable` with `store volatile 0x554e0000|id`
            // at `0x40050` so traps identify which `unreachable` fired in `.untag.ll`.
            if let Some(target) = self.settings.tag_unreachable.as_deref() {
                let matched = target == "ALL"
                    || target
                        .split(',')
                        .any(|s| !s.is_empty() && (fn_name.contains(s) || stem.contains(s)));
                if matched {
                    if let Ok(opt_ir) = std::fs::read_to_string(&opt_ir_path) {
                        let (tagged, n) = inject_unreachable_tagging(&opt_ir);
                        let _ = std::fs::write(&opt_ir_path, &tagged);
                        let _ = std::fs::write(
                            self.scratch_dir.join(format!("{}.untag.ll", stem)),
                            &tagged,
                        );
                        eprintln!("[azul-web] M12.7: tagged {} unreachables in {}", n, stem);
                    }
                }
            }

            // `AZ_FUEL`: instrument terminators with a tick counter trapping at `AZ_FUEL_LIMIT`
            // (see `inject_fuel`; use `AZ_WASM_DEBUG=1` to get named stack traces).
            if let Some(target) = self.settings.fuel.as_deref() {
                let is_wrapper =
                    export_as.starts_with("AzStartup_") || export_as.contains("AzBoundary_");
                let matched = (target == "ALL" && !is_wrapper)
                    || target
                        .split(',')
                        .any(|s| !s.is_empty() && (fn_name.contains(s) || stem.contains(s)));
                if matched {
                    if let Ok(opt_ir) = std::fs::read_to_string(&opt_ir_path) {
                        let (fueled, n) = inject_fuel(&opt_ir, &self.settings);
                        let _ = std::fs::write(&opt_ir_path, &fueled);
                        // Save for id->block mapping: the trap's 0x40070 = the
                        // Nth `call @__az_fuel(i32 N)` here = the looping block.
                        let _ = std::fs::write(
                            self.scratch_dir.join(format!("{}.fuel.ll", stem)),
                            &fueled,
                        );
                        eprintln!("[azul-web] M12.7: fueled {} terminators in {}", n, stem);
                    }
                }
            }

            let llc_opt: &str = opt_flag_for(&self.settings, fn_name);
            run_tool(
                tools.llc,
                &[
                    "-mtriple=wasm32-unknown-unknown",
                    "-filetype=obj",
                    llc_opt,
                    "-o",
                    obj_path.to_str().expect("scratch path is utf-8"),
                    opt_ir_path.to_str().expect("scratch path is utf-8"),
                ],
                fn_name,
                &self.settings.temp_dir,
            )?;
        }

        // S0 cache-v2a: persist the freshly produced object under its
        // content key for the next bundle walk / server restart.
        if let Some(cp) = obj_cache_file.as_deref() {
            let _ = std::fs::copy(&obj_path, cp);
        }

        // produce_object_for stops here — caller decides whether to
        // wasm-ld this object alone or link several together.
        Ok(obj_path)
    }

    /// Default per-callback pipeline: lift a single function and link its `.o` into `.wasm`.
    fn pipeline_single(
        &self,
        fn_name: &str,
        fn_addr: usize,
        fn_size: usize,
        sig: &CallbackSignature,
        export_as: &str,
    ) -> Result<WasmModule, TranspileError> {
        // Single-callback lifts use a fixed synthetic `lift_addr` (only one object is linked).
        let lift_addr: u64 = 0x100000000;
        let obj_path =
            self.produce_object_for(fn_name, fn_addr, fn_size, sig, export_as, lift_addr)?;
        let tools = self.tools(fn_name)?;
        let stem = sanitize_filename(fn_name);
        let wasm_path = self.scratch_dir.join(format!("{}.wasm", stem));
        let export_flag = format!("--export={}", export_as);
        run_tool(
            tools.wasm_ld,
            &[
                "--no-entry",
                &export_flag,
                "--allow-undefined",
                "-o",
                wasm_path.to_str().expect("scratch path is utf-8"),
                obj_path.to_str().expect("scratch path is utf-8"),
            ],
            fn_name,
            &self.settings.temp_dir,
        )?;
        let wasm_bytes = std::fs::read(&wasm_path).map_err(|e| TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!("read {}: {e}", wasm_path.display()),
        })?;
        Ok(WasmModule {
            content_hash: super::fnv1a64_hex(&wasm_bytes),
            bytes: wasm_bytes,
            exports: vec![export_as.to_string()],
            // External `call` imports are currently left empty (treated as self-contained).
            imports_from_mini: Vec::new(),
            used_boundaries: Vec::new(),
        })
    }

    /// Link `.o` files into one `.wasm` module exporting `exports` (used for `azul-mini.wasm`).
    ///
    /// Passes `--import-table` so the funcref table comes from `env.__indirect_function_table`
    /// (populated by JS with per-callback `callback` exports for `__az_call_indirect`).
    fn link_objects_to_wasm(
        &self,
        objects: &[PathBuf],
        exports: &[String],
        output_stem: &str,
        memory_mode: MemoryMode,
        accessed_pages: &std::collections::HashSet<usize>,
        accessed_ranges: &std::collections::HashSet<(usize, usize)>,
    ) -> Result<Vec<u8>, TranspileError> {
        // Native `lld::wasm` path (`AZ_NATIVE_REMILL=1`); C++ wrapper uses temp files for lld.
        // Initial memory 128 MiB matches `SymbolTable::assign_synthetic_addresses` bands:
        //   [0 .. 64 KiB)       wasm stack zone
        //   [64 KiB .. ~1 MiB)  user binary band
        //   [~1 MiB .. ~81 MiB) libazul image band (__TEXT + __DATA)
        //   [96 MiB .. 128 MiB) bump heap (~32 MiB; grows via `memory.grow` if needed)
        let initial_memory_bytes: u32 = 512 * 1024 * 1024;
        let import_memory = matches!(memory_mode, MemoryMode::ImportMemory);
        // Share JS-owned `env.__indirect_function_table` across both `OwnMemory` and `ImportMemory`
        // modules so `__az_call_indirect` resolves per-callback exports.
        let import_table = true;
        let debug_link = self.settings.wasm_debug;
        if self.use_native_remill() {
            #[cfg(feature = "web-transpiler-static")]
            {
                let mut obj_bytes: Vec<Vec<u8>> = Vec::with_capacity(objects.len());
                for p in objects {
                    let bytes = std::fs::read(p).map_err(|e| TranspileError {
                        fn_name: output_stem.to_string(),
                        reason: format!("read {}: {e}", p.display()),
                    })?;
                    obj_bytes.push(bytes);
                }
                let linked = super::native_remill::wasm_link(
                    &obj_bytes,
                    exports,
                    import_memory,
                    import_table,
                    initial_memory_bytes,
                )
                .map_err(|e| TranspileError {
                    fn_name: output_stem.to_string(),
                    reason: format!("native wasm_link: {}", e),
                })?;
                let mut final_wasm = if debug_link {
                    linked
                } else {
                    // Run wasm-opt -Oz on the linked output for the same
                    // size win the subprocess path gets below.
                    let pre_opt_path = self
                        .scratch_dir
                        .join(format!("{}.pre-opt.wasm", output_stem));
                    let _ = std::fs::write(&pre_opt_path, &linked);
                    postprocess_wasm_opt(&pre_opt_path, output_stem, &self.settings)
                        .unwrap_or(linked)
                };
                relocate_stack_if_non_mini(&mut final_wasm, memory_mode, output_stem);
                inject_user_binary_data_segments(
                    &mut final_wasm,
                    accessed_pages,
                    accessed_ranges,
                    output_stem,
                    &self.settings,
                );
                return Ok(final_wasm);
            }
        }
        let tools = self.tools(output_stem)?;
        let wasm_path = self.scratch_dir.join(format!("{}.wasm", output_stem));
        // Set `AZ_WASM_DEBUG=1` to keep the names section + dwarf and
        // skip wasm-opt — lets `wasm-objdump` and stack traces show
        // the lifted-symbol names (`sub_<canonical_addr>`).
        let mut args: Vec<String> = vec![
            "--no-entry".to_string(),
            "--allow-undefined".to_string(),
            // Strip unreachable sections/metadata and run cross-object LTO (`--lto-O2`).
            "--gc-sections".to_string(),
        ];
        if !debug_link {
            args.push("--strip-all".to_string());
            // `--lto-O3` minimizes final wasm size via cross-object DCE of globals/constants
            // after per-object `opt -Oz`. `AZ_LTO_LEVEL` overrides the level (default 3).
            let lto_lvl = self
                .settings
                .lto_level
                .clone()
                .unwrap_or_else(|| "3".to_string());
            args.push(format!("--lto-O{}", lto_lvl));
        } else {
            // --keep-section preserves the function-names custom
            // section so wasm-objdump can map indices → `sub_<addr>`.
            args.push("--lto-O0".to_string());
            args.push("--keep-section=name".to_string());
        }
        // `AZ_WASM_LD_MLLVM=<comma-sep flags>`: forward `-mllvm <flag>` to the LTO backend.
        if let Some(mllvm) = self.settings.wasm_ld_mllvm.as_deref() {
            for f in mllvm.split(',').filter(|s| !s.is_empty()) {
                args.push("-mllvm".to_string());
                args.push(f.to_string());
            }
        }
        if import_table {
            args.push("--import-table".to_string());
        }
        args.push("-o".to_string());
        args.push(wasm_path.to_string_lossy().into_owned());
        if import_memory {
            // Per-cb/layout modules import `env.memory` so JS can alias them to mini's linear memory.
            args.push("--import-memory".to_string());
        }
        args.push(format!("--initial-memory={}", initial_memory_bytes));
        for e in exports {
            args.push(format!("--export={}", e));
        }
        for p in objects {
            args.push(p.to_string_lossy().into_owned());
        }
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run_tool(tools.wasm_ld, &arg_refs, output_stem, &self.settings.temp_dir)?;
        // Best-effort `wasm-opt -Oz` post-pass (~10-20% further size reduction); falls back on error.
        let opt_bytes = if debug_link {
            None
        } else {
            postprocess_wasm_opt(&wasm_path, output_stem, &self.settings)
        };
        let mut final_wasm = match opt_bytes {
            Some(b) => b,
            None => std::fs::read(&wasm_path).map_err(|e| TranspileError {
                fn_name: output_stem.to_string(),
                reason: format!("read {}: {e}", wasm_path.display()),
            })?,
        };
        relocate_stack_if_non_mini(&mut final_wasm, memory_mode, output_stem);
        inject_user_binary_data_segments(
            &mut final_wasm,
            accessed_pages,
            accessed_ranges,
            output_stem,
            &self.settings,
        );
        Ok(final_wasm)
    }

    /// Recursively lift `roots` and all reachable dependencies, stopping at known leaves
    /// and already-visited native addresses.
    ///
    /// - Roots export wrappers named `export_as`; dependencies export `sub_<addr_hex>` bodies
    ///   and unused `__az_dep_*` wrappers are stripped by `--gc-sections`.
    /// - Depth is capped at `opts.max_recursive_depth` (default `DEFAULT_CB_MAX_DEPTH`).
    /// - Unresolved externs become no-op stubs; known leaves use helper IR bodies.
    pub fn lift_with_transitive_deps(
        &self,
        roots: Vec<TransitiveLiftRoot>,
    ) -> Result<WasmModule, TranspileError> {
        self.lift_with_transitive_deps_ex(
            roots,
            LiftOpts {
                max_recursive_depth: self.settings.cb_max_depth,
                ..LiftOpts::default()
            },
        )
    }

    /// Variant of [`Self::lift_with_transitive_deps`] with per-call link options
    /// (`extra_objects`, `memory_mode`, `output_stem`, and `max_recursive_depth`).
    pub fn lift_with_transitive_deps_ex(
        &self,
        roots: Vec<TransitiveLiftRoot>,
        opts: LiftOpts,
    ) -> Result<WasmModule, TranspileError> {
        // Pre-walk the dependency graph on native pipeline to batch-lift in one call,
        // amortizing `LoadArchSemantics` (~30 ms per function).
        if self.use_native_remill() {
            #[cfg(feature = "web-transpiler-static")]
            return self.lift_with_transitive_deps_batched(roots, &opts);
        }
        self.lift_with_transitive_deps_sequential(roots, &opts)
    }

    fn lift_with_transitive_deps_sequential(
        &self,
        roots: Vec<TransitiveLiftRoot>,
        opts: &LiftOpts,
    ) -> Result<WasmModule, TranspileError> {
        // Overlap `opt`+`llc` workers with discovery/lifting; `?`/`return` propagate out of the scope.
        struct ObjJob {
            obj_idx: usize,
            name: String,
            addr: usize,
            lift_addr: u64,
            sig: CallbackSignature,
            export_as: String,
            cache_key: (usize, String),
            raw_ir: String,
        }
        struct ObjJobMeta {
            obj_idx: usize,
            name: String,
            addr: usize,
            lift_addr: u64,
            sig: CallbackSignature,
            export_as: String,
            cache_key: (usize, String),
        }
        // Shared pool state (created before the spawns; scoped threads may
        // borrow it). Jobs append during the walk; workers claim by index
        // under the queue lock (no overshoot); results key on obj_idx.
        let pool_jobs: std::sync::Mutex<Vec<Option<ObjJob>>> = std::sync::Mutex::new(Vec::new());
        let pool_claimed = std::sync::atomic::AtomicUsize::new(0);
        let pool_done = std::sync::atomic::AtomicBool::new(false);
        let pool_results: std::sync::Mutex<
            std::collections::HashMap<usize, Result<PathBuf, TranspileError>>,
        > = std::sync::Mutex::new(std::collections::HashMap::new());
        let n_workers = self.settings.lift_jobs.unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get().saturating_sub(2).clamp(1, 10))
                .unwrap_or(4)
        });
        std::thread::scope(|__pool_sc| -> Result<WasmModule, TranspileError> {
            // Cap per-root transitive closure size (`LiftOpts::max_recursive_depth`); shared
            // dependencies hit `object_cache` in O(1), so this primarily bounds fan-out.
            let max_recursive_depth = opts.max_recursive_depth;

            let mut pool_handles = Vec::new();
            for _ in 0..n_workers {
                // Use an 8 MiB worker stack (default 2 MiB risks stack overflow on large LLVM IR).
                let spawned = std::thread::Builder::new()
                    .stack_size(32 * 1024 * 1024)
                    .spawn_scoped(__pool_sc, || loop {
                        let job = {
                            let mut q = pool_jobs.lock().unwrap();
                            let c = pool_claimed.load(std::sync::atomic::Ordering::SeqCst);
                            if c < q.len() {
                                pool_claimed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                q[c].take()
                            } else {
                                None
                            }
                        };
                        match job {
                            Some(j) => {
                                let r = self.produce_object_from_lifted_ir(
                                    &j.name,
                                    j.addr,
                                    j.lift_addr,
                                    &j.sig,
                                    &j.export_as,
                                    &j.raw_ir,
                                );
                                pool_results.lock().unwrap().insert(j.obj_idx, r);
                            }
                            None => {
                                if pool_done.load(std::sync::atomic::Ordering::SeqCst) {
                                    let q_len = pool_jobs.lock().unwrap().len();
                                    if pool_claimed.load(std::sync::atomic::Ordering::SeqCst)
                                        >= q_len
                                    {
                                        break;
                                    }
                                }
                                std::thread::sleep(std::time::Duration::from_millis(15));
                            }
                        }
                    });
                match spawned {
                    Ok(h) => pool_handles.push(h),
                    Err(e) => {
                        eprintln!(
                            "[azul-web] could not spawn object-pool worker ({e}) — continuing \
                             with fewer"
                        );
                        break;
                    }
                }
            }

            let mut visited: HashSet<usize> = HashSet::new();
            let mut queue: VecDeque<TransitiveLiftTarget> = VecDeque::new();
            let mut object_paths: Vec<PathBuf> = Vec::new();
            let mut exports: Vec<String> = Vec::new();
            // Functions that defeated remill and were Leaf-stubbed (see the
            // resilience branch below). Summarized after the loop so the
            // stub count is visible in one line, not buried per-fn.
            let mut stubbed_fns: Vec<String> = Vec::new();
            // Collect referenced `adrp` page targets so the data mirror ships only accessed pages.
            let mut accessed_pages: HashSet<usize> = HashSet::new();
            // Collect exact `(native_addr, len)` data ranges from `adrp+ldr` pairs.
            let mut accessed_ranges: HashSet<(usize, usize)> = HashSet::new();
            // Boundary canonical addresses surfaced during BFS (returned via `WasmModule.used_boundaries`).
            let mut used_boundaries: HashSet<usize> = HashSet::new();
            // Flattened per-root extra exports appended to `--export` (e.g. boundary `sub_<canonical_hex>`).
            let mut extra_exports: Vec<String> = Vec::new();
            for r in &roots {
                extra_exports.extend(r.extra_exports.iter().cloned());
            }

            // Only the mini runtime (`AzStartup_*`) executes cascade/shaping indirect-`br` epilogues.
            let is_mini_runtime = roots.iter().any(|r| r.fn_name.starts_with("AzStartup_"));

            for root in roots {
                queue.push_back(TransitiveLiftTarget::Root(root));
            }

            // Force-enqueue outlined epilogue helpers containing SP restores (~634 of ~8048
            // outlined functions): reached via indirect `br` tail-jumps invisible to static scan,
            // so omitting them skips epilogue SP restores while lifting all 8048 exceeds the 4096 cap.
            if is_mini_runtime {
                if let Some(table) = symbol_table::get() {
                    let mut enq = 0usize;
                    let mut bump = 0usize;
                    for (_a, e) in table.iter() {
                        // Force-enqueue `BumpAlloc`-class functions (e.g. `__rust_dealloc`) so
                        // indirect calls/tail-jumps find a dispatcher case instead of hitting `__remill_MISSING_BLOCK`.
                        if e.classification.is_bump_alloc() {
                            queue.push_back(TransitiveLiftTarget::Dep {
                                name: e.canonical_name.clone(),
                                addr: e.canonical_addr,
                                size: if e.size > 0 {
                                    e.size
                                } else {
                                    super::LIFT_READ_WINDOW
                                },
                            });
                            bump += 1;
                            continue;
                        }
                        // Force-enqueue jump-table-only targets reached via indirect `blr` so they
                        // receive dispatcher cases rather than returning garbage from `__remill_MISSING_BLOCK`.
                        const JT_SEEDS: &[&str] = &[
                            "get_ua_property",
                            "determine_formatting_context_for_display",
                            "4Once4call",
                            // Enqueue `azul_core::task` time helpers reached only via callback
                            // struct function pointers (`GetSystemTimeCallback`).
                            "4task7Instant3now",
                            "4task11std_instant",
                        ];
                        if e.classification.is_recursable()
                            && JT_SEEDS.iter().any(|s| e.canonical_name.contains(s))
                        {
                            eprintln!("[azul-web]   jt-seed: {}", e.canonical_name);
                            queue.push_back(TransitiveLiftTarget::Dep {
                                name: e.canonical_name.clone(),
                                addr: e.canonical_addr,
                                size: if e.size > 0 {
                                    e.size
                                } else {
                                    super::LIFT_READ_WINDOW
                                },
                            });
                            bump += 1;
                            continue;
                        }
                        // Outlined function with an SP restore anywhere is a tail-jumped epilogue
                        // (name-gated to avoid altering jump-table seed discovery).
                        if !e.canonical_name.contains("OUTLINED_FUNCTION")
                            || !e.classification.is_recursable()
                        {
                            continue;
                        }
                        let scan = if e.size > 0 { e.size.min(256) } else { 64 };
                        let bytes = unsafe {
                            std::slice::from_raw_parts(e.canonical_addr as *const u8, scan)
                        };
                        let mut restores_sp = false;
                        let mut o = 0usize;
                        while o + 4 <= bytes.len() {
                            let ins = u32::from_le_bytes([
                                bytes[o],
                                bytes[o + 1],
                                bytes[o + 2],
                                bytes[o + 3],
                            ]);
                            if (ins & 0xFFC0_03FF) == 0x9100_03FF
                                || ((ins >> 22) == 0x2A3 && ((ins >> 5) & 0x1F) == 31)
                            {
                                restores_sp = true;
                                break;
                            }
                            o += 4;
                        }
                        if restores_sp {
                            queue.push_back(TransitiveLiftTarget::Dep {
                                name: e.canonical_name.clone(),
                                addr: e.canonical_addr,
                                size: if e.size > 0 {
                                    e.size
                                } else {
                                    super::LIFT_READ_WINDOW
                                },
                            });
                            enq += 1;
                        }
                    }
                    eprintln!(
                        "[azul-web]   force-enqueued {} SP-restoring _OUTLINED_FUNCTION_* \
                         epilogues + {} BumpAlloc fns (indirect-call dispatcher targets)",
                        enq, bump
                    );
                }
            }

            let canonical_sig = signature_for_callback_kind("Callback");
            let mut lifted_count = 0usize;

            let mut job_meta: Vec<ObjJobMeta> = Vec::new();
            while let Some(target) = queue.pop_front() {
                let (name, addr, size, sig, export_as) = match target {
                    TransitiveLiftTarget::Root(r) => {
                        (r.fn_name, r.fn_addr, r.fn_size, r.sig, r.export_as)
                    }
                    TransitiveLiftTarget::Dep { name, addr, size } => (
                        name,
                        addr,
                        size,
                        canonical_sig.clone(),
                        format!("__az_dep_{:x}", addr),
                    ),
                };

                if !visited.insert(addr) {
                    continue;
                }
                // Set when this iteration lifts fresh; consumed by the dep walk.
                let mut walk_ir: Option<String> = None;
                lifted_count += 1;
                if lifted_count > max_recursive_depth {
                    return Err(TranspileError {
                        fn_name: name,
                        reason: format!(
                            "transitive lift exceeded {} functions — runaway recursion?",
                            max_recursive_depth
                        ),
                    });
                }

                // Harvest adrp pages from this fn's bytes before lift.
                let fn_bytes_slice = unsafe { std::slice::from_raw_parts(addr as *const u8, size) };
                for page in scan_guest_page_targets(fn_bytes_slice, addr) {
                    accessed_pages.insert(page);
                }
                // Collect exact `(addr, len)` data ranges read by guest instructions.
                for r in scan_guest_data_accesses(fn_bytes_slice, addr) {
                    accessed_ranges.insert(r);
                }

                // Enqueue cross-function tail-call targets (`b <addr>` on arm64, `jmp <rel>` on x86-64).
                // Remill lowers these to `__remill_missing_block` instead of `sub_<hex>` externs,
                // so without `scan_guest_tail_call_targets` the targets stay unlifted and return garbage.
                {
                    let mut tail_deps: Vec<(String, usize, usize)> = Vec::new();
                    if let Some(table) = symbol_table::get() {
                        for target in scan_guest_tail_call_targets(fn_bytes_slice, addr) {
                            // A branch is a cross-function tail call iff its target matches a
                            // distinct function entry via exact `table.lookup` (not range checks, as
                            // over-estimated symbol sizes can swallow adjacent tiny outlined functions).
                            if let Some(e) = table.lookup(target) {
                                if e.canonical_addr != addr
                                    && e.classification.is_recursable()
                                    && !visited.contains(&e.canonical_addr)
                                {
                                    tail_deps.push((
                                        e.canonical_name.clone(),
                                        e.canonical_addr,
                                        if e.size > 0 {
                                            e.size
                                        } else {
                                            super::LIFT_READ_WINDOW
                                        },
                                    ));
                                }
                            }
                        }
                    }
                    for (nm, a, sz) in tail_deps {
                        eprintln!(
                            "[azul-web]   tail-call dep: → {}@0x{:x} size={} (from {})",
                            nm, a, sz, name,
                        );
                        queue.push_back(TransitiveLiftTarget::Dep {
                            name: nm,
                            addr: a,
                            size: sz,
                        });
                    }
                }

                // Lift at the per-image synthetic address (`--address=`) for low wasm offsets;
                // use `native_to_synth` instead of `lookup` so synthesized PDB-gap entries still resolve.
                let lift_addr = symbol_table::get()
                    .and_then(|t| {
                        t.lookup(addr)
                            .map(|e| e.synthetic_addr)
                            .or_else(|| t.native_to_synth(addr))
                    })
                    .map(|s| s as u64)
                    .unwrap_or(addr as u64);

                // Reuse cached `.o` per `(addr, export_as)` before running the lift+compile chain.
                let cache_key = (addr, export_as.clone());
                let cached = self.object_cache.lock().unwrap().get(&cache_key).cloned();
                let obj = match cached {
                    Some(p) => {
                        eprintln!(
                            "[azul-web]   transitive[{}]: cached {} addr=0x{:016x} → {}",
                            lifted_count,
                            name,
                            addr,
                            p.display()
                        );
                        p
                    }
                    None => {
                        eprintln!(
                            "[azul-web]   transitive[{}]: lifting {} addr=0x{:016x} size={} \
                             export_as={}",
                            lifted_count, name, addr, size, export_as
                        );
                        // Substitute a `Leaf` stub `.o` if remill fails on one function so the rest
                        // of the closure still links. Only remill lifting runs inside the walk;
                        // `opt`+`llc` object compilation runs in the deferred worker pool.
                        match self.lift_fn(&name, addr, size, lift_addr) {
                            Ok(raw_ir) => {
                                walk_ir = Some(raw_ir.clone());
                                let obj_idx = object_paths.len();
                                object_paths.push(PathBuf::new()); // patched at drain
                                exports.push(export_as.clone());
                                job_meta.push(ObjJobMeta {
                                    obj_idx,
                                    name: name.clone(),
                                    addr,
                                    lift_addr,
                                    sig: sig.clone(),
                                    export_as: export_as.clone(),
                                    cache_key: cache_key.clone(),
                                });
                                pool_jobs.lock().unwrap().push(Some(ObjJob {
                                    obj_idx,
                                    name: name.clone(),
                                    addr,
                                    lift_addr,
                                    sig: sig.clone(),
                                    export_as: export_as.clone(),
                                    cache_key: cache_key.clone(),
                                    // Keep lifted IR in memory so same-named monomorphizations do not
                                    // overwrite `<fn_name>.lifted.ll` before worker threads read it.
                                    raw_ir,
                                }));
                            }
                            Err(e) => {
                                eprintln!(
                                    "[azul-web]   ⚠ transitive[{}]: {} FAILED to lift ({}) — \
                                     substituting a Leaf stub (returns 0). If this fn is on a hot \
                                     path the wasm will misbehave; classify it or fix the lifter. \
                                     (compendium B1: x86 SSE/jump-table lifter gap)",
                                    lifted_count, name, e.reason
                                );
                                stubbed_fns.push(name.clone());
                                let stub = self.produce_leaf_stub_object(
                                    &name, addr, &sig, &export_as, lift_addr,
                                )?;
                                self.object_cache
                                    .lock()
                                    .unwrap()
                                    .insert(cache_key, stub.clone());
                                object_paths.push(stub);
                                exports.push(export_as);
                                // Stub has no lifted IR → no externs → no
                                // deps to enqueue. Skip the dep-walk.
                                continue;
                            }
                        }
                        PathBuf::new() // unused marker; real path lands at drain
                    }
                };
                if obj != PathBuf::new() {
                    object_paths.push(obj);
                    exports.push(export_as);
                }

                // Scan `build_extra_data` referenced `.rdata` regions for 8-byte-aligned function
                // pointers (vtables, jump tables, `fmt::Arguments`) so indirect dispatch has cases.
                if let Some(table) = symbol_table::get() {
                    let fn_bytes = unsafe { core::slice::from_raw_parts(addr as *const u8, size) };
                    let mut data_fnptrs = 0usize;
                    for (raddr, rlen) in scan_guest_data_accesses(fn_bytes, addr) {
                        if rlen == 0 || rlen > 65536 {
                            continue;
                        }
                        // SAFETY: same provenance as build_extra_data's read —
                        // an adrp/lea-referenced range inside the live image.
                        let data = unsafe { core::slice::from_raw_parts(raddr as *const u8, rlen) };
                        let start = (8 - (raddr % 8)) % 8;
                        let mut i = start;
                        while i + 8 <= data.len() {
                            let v = u64::from_le_bytes(data[i..i + 8].try_into().unwrap()) as usize;
                            i += 8;
                            if v < 0x1000 {
                                continue;
                            }
                            let Some(e) = table.resolve(v) else { continue };
                            if e.canonical_addr != v || !e.classification.is_recursable() {
                                continue;
                            }
                            if visited.contains(&e.canonical_addr) {
                                continue;
                            }
                            queue.push_back(TransitiveLiftTarget::Dep {
                                name: e.canonical_name.clone(),
                                addr: e.canonical_addr,
                                size: if e.size > 0 {
                                    e.size
                                } else {
                                    super::LIFT_READ_WINDOW
                                },
                            });
                            data_fnptrs += 1;
                        }
                    }
                    if data_fnptrs > 0 {
                        eprintln!(
                            "[azul-web]     data fn-ptrs: {} target(s) enqueued from {}'s \
                             referenced .rdata",
                            data_fnptrs, name,
                        );
                    }
                }

                // Parse deps from the in-memory lifted IR rather than `<fn_name>.lifted.ll` to avoid
                // worker pool races and same-named monomorphization overwrites.
                let stem = sanitize_filename(&name);
                let lifted_ir_path = self.scratch_dir.join(format!("{}.lifted.ll", stem));
                let lifted_ir = match walk_ir
                    .take()
                    .map_or_else(|| std::fs::read_to_string(&lifted_ir_path), Ok)
                {
                    Ok(s) => s,
                    Err(_) => {
                        // remill should always produce the .lifted.ll
                        // — if it's missing, something upstream went
                        // wrong; just continue without enqueueing deps.
                        continue;
                    }
                };
                // Enqueue `Recursable` dependencies from canonicalized `@sub_<hex>` externs.
                let rewritten_for_walk = match symbol_table::get() {
                    Some(table) => {
                        rewrite_sub_names_to_canonical(&lifted_ir, table, addr, lift_addr)
                    }
                    None => lifted_ir.clone(),
                };
                for sym in parse_extern_sub_declares(&rewritten_for_walk) {
                    let Some(canonical_synth) = parse_sub_hex_as_addr(&sym) else {
                        eprintln!("[azul-web]     dep: {} (canonical hex parse failed)", sym);
                        continue;
                    };
                    // Map post-rewrite synth address back to its native `canonical_addr` for lifting.
                    let entry = match symbol_table::get()
                        .and_then(|t| t.lookup_by_synth(canonical_synth))
                    {
                        Some(e) => e.clone(),
                        None => {
                            // Unsymboled in-image call target (PDB gap): synthesize a `Recursable`
                            // entry and lift it rather than stubbing.
                            match symbol_table::get()
                                .and_then(|t| t.synthesize_text_entry(canonical_synth))
                            {
                                Some(e) => {
                                    eprintln!(
                                        "[azul-web]     dep: {} synth=0x{:x} — SYNTHESIZED \
                                         Recursable (PDB coverage gap), size={}",
                                        sym, canonical_synth, e.size,
                                    );
                                    e
                                }
                                None => {
                                    eprintln!(
                                        "[azul-web]     dep: {} synth=0x{:x} not in any image \
                                         (external) — skipping",
                                        sym, canonical_synth,
                                    );
                                    continue;
                                }
                            }
                        }
                    };
                    let already_visited = visited.contains(&entry.canonical_addr);
                    eprintln!(
                        "[azul-web]     dep: {} → resolved={}@0x{:016x} class={:?} visited={}  \
                         (pulled in by {})",
                        sym,
                        entry.canonical_name,
                        entry.canonical_addr,
                        entry.classification,
                        already_visited,
                        name,
                    );
                    if already_visited {
                        continue;
                    }
                    // Record `BoundaryImport` addresses before the recursable check; they become
                    // env imports in this wasm and ship as separate per-function shards.
                    if entry.classification.is_boundary_import() {
                        used_boundaries.insert(entry.canonical_addr);
                        continue;
                    }
                    if !entry.classification.is_recursable() {
                        // Known leaf/helper classifications get bodies from helper IR; do not recurse.
                        continue;
                    }
                    queue.push_back(TransitiveLiftTarget::Dep {
                        name: entry.canonical_name.clone(),
                        addr: entry.canonical_addr,
                        size: if entry.size > 0 {
                            entry.size
                        } else {
                            super::LIFT_READ_WINDOW
                        },
                    });
                }
                // Scan guest bytes for code pointers (`lea`/const-data vtable entries) missed
                // by the static IR extern walk so indirect dispatch has cases for them.
                {
                    let fn_bytes = unsafe { std::slice::from_raw_parts(addr as *const u8, size) };
                    let mut ptr_targets = scan_guest_code_addr_targets(fn_bytes, addr);
                    ptr_targets.extend(scan_guest_data_code_ptrs(fn_bytes, addr));
                    if let Some(table) = symbol_table::get() {
                        for t in ptr_targets {
                            let Some(entry) = table.resolve(t) else {
                                continue;
                            };
                            if entry.classification.is_boundary_import() {
                                used_boundaries.insert(entry.canonical_addr);
                                continue;
                            }
                            if !entry.classification.is_recursable() {
                                continue;
                            }
                            if visited.contains(&entry.canonical_addr) {
                                continue;
                            }
                            queue.push_back(TransitiveLiftTarget::Dep {
                                name: entry.canonical_name.clone(),
                                addr: entry.canonical_addr,
                                size: if entry.size > 0 {
                                    entry.size
                                } else {
                                    super::LIFT_READ_WINDOW
                                },
                            });
                        }
                    }
                }
            }

            // Append deduplicated per-root extra exports (e.g. boundary `sub_<canonical_hex>` bodies).
            for extra in &extra_exports {
                if !exports.iter().any(|e| e == extra) {
                    exports.push(extra.clone());
                }
            }
            // Append caller-supplied passthrough exports (e.g. bump helpers in `extra_objects`).
            for extra in &opts.extra_exports_passthrough {
                if !exports.iter().any(|e| e == extra) {
                    exports.push(extra.clone());
                }
            }
            // Append caller-supplied prelinked objects (e.g. `bump_helpers.o`).
            for obj in &opts.extra_objects {
                object_paths.push(obj.clone());
            }

            // Overlapped pool: the walk already fed every job to the live
            // workers; signal completion, join, then commit results in order.
            pool_done.store(true, std::sync::atomic::Ordering::SeqCst);
            if !job_meta.is_empty() {
                eprintln!(
                    "[azul-web] joining object pool: {} job(s), {} worker(s) (AZ_LIFT_JOBS \
                     overrides)",
                    job_meta.len(),
                    n_workers,
                );
            }
            for h in pool_handles {
                let _ = h.join();
            }
            {
                let mut results = pool_results.lock().unwrap();
                for m in &job_meta {
                    let r = results
                        .remove(&m.obj_idx)
                        .expect("pool worker filled every claimed job");
                    match r {
                        Ok(p) => {
                            self.object_cache
                                .lock()
                                .unwrap()
                                .insert(m.cache_key.clone(), p.clone());
                            object_paths[m.obj_idx] = p;
                        }
                        Err(e) => {
                            eprintln!(
                                "[azul-web]   ⚠ object production FAILED for {} ({}) — Leaf stub",
                                m.name, e.reason,
                            );
                            stubbed_fns.push(m.name.clone());
                            let stub = self.produce_leaf_stub_object(
                                &m.name,
                                m.addr,
                                &m.sig,
                                &m.export_as,
                                m.lift_addr,
                            )?;
                            self.object_cache
                                .lock()
                                .unwrap()
                                .insert(m.cache_key.clone(), stub.clone());
                            object_paths[m.obj_idx] = stub;
                        }
                    }
                }
            }

            eprintln!(
                "[azul-web] transitive lift complete: {} functions lifted, {} unique exports",
                visited.len(),
                exports.len()
            );
            if !stubbed_fns.is_empty() {
                eprintln!(
                    "[azul-web] ⚠ {} function(s) Leaf-stubbed (remill could not lift them): {}",
                    stubbed_fns.len(),
                    stubbed_fns.join(", ")
                );
                LIFT_FAILURES.fetch_add(
                    stubbed_fns.len() as u32,
                    std::sync::atomic::Ordering::Relaxed,
                );
            }

            // Build indirect-call dispatcher (`__az_indirect_dispatch`) routing register-indirect
            // calls and `br` tail-calls to lifted `@sub_<csynth>` bodies (`AZ_NO_INDIRECT_DISPATCH=1` disables).
            if !self.settings.no_indirect_dispatch {
                let cs = self.dispatcher_csynths(visited.iter().copied());
                if let Some(o) = self.emit_indirect_dispatcher_obj(&cs) {
                    object_paths.push(o);
                    // Export so the strong def is kept (not gc-stripped) and
                    // wins over emit_helper_ir's per-.o weak no-op default.
                    if !exports.iter().any(|e| e == "__az_indirect_dispatch") {
                        exports.push("__az_indirect_dispatch".to_string());
                    }
                }
            }

            let bytes = self.link_objects_to_wasm(
                &object_paths,
                &exports,
                &opts.output_stem,
                opts.memory_mode,
                &accessed_pages,
                &accessed_ranges,
            )?;
            let mut boundaries: Vec<usize> = used_boundaries.into_iter().collect();
            boundaries.sort_unstable();
            if !boundaries.is_empty() {
                eprintln!(
                    "[azul-web] transitive lift (sequential): used {} boundary imports",
                    boundaries.len(),
                );
            }
            Ok(WasmModule {
                content_hash: super::fnv1a64_hex(&bytes),
                bytes,
                exports,
                imports_from_mini: Vec::new(),
                used_boundaries: boundaries,
            })
        })
    }

    /// Build and compile the indirect-call dispatcher `.o` for `cases`.
    ///
    /// Emits a strong `@__az_indirect_dispatch` overriding helper IR's weak no-op so
    /// indirect calls (`blr`) and tail-jumps (`br`) dispatch to lifted `@sub_<hex>` bodies.
    fn emit_indirect_dispatcher_obj(&self, cases: &[(u64, u64)]) -> Option<PathBuf> {
        if cases.is_empty() {
            return None;
        }
        let mut ir = String::with_capacity(cases.len() * 96 + 512);
        ir.push_str(
            "target datalayout = \"e-m:e-i8:8:32-i16:16:32-i64:64-i128:128-n32:64-S128\"\n",
        );
        ir.push_str("target triple = \"aarch64-apple-macosx-macho\"\n");
        ir.push_str("%struct.State = type opaque\n");
        ir.push_str("declare ptr @__remill_write_memory_32(ptr, i64, i32)\n");
        ir.push_str("declare i32 @__remill_read_memory_32(ptr, i64)\n");
        ir.push_str("declare i64 @__remill_read_memory_64(ptr, i64)\n");
        // Synth base of `__thread_data` for the TLV case (`None` when image has no thread-locals).
        let tlv_tls_base: Option<u32> = symbol_table::get().and_then(|t| t.tlv_tls_base_synth());
        // Call the internal remill-ABI `@sub_<csynth>(ptr state, i64 pc, ptr memory)` body,
        // not the JS-ABI `@__az_dep_<addr>` wrapper (whose signature differs and fails to link).
        let mut declared: HashSet<u64> = HashSet::new();
        for (_label, c) in cases {
            if declared.insert(*c) {
                ir.push_str(&format!("declare ptr @sub_{:x}(ptr, i64, ptr)\n", c));
            }
        }
        // Intercept loaded IAT imports (KERNEL32 / ntdll / VCRUNTIME140) whose addresses are
        // outside the symbol table and stay raw in mirrored memory. Resolved in the host
        // process so addresses match the mirrored IAT (the dispatcher `.o` is uncached per run).
        let import_cases = intercepted_import_labels(cases);
        for (label, kind, name) in &import_cases {
            eprintln!(
                "[azul-web]   M12.7: IAT import {} → 0x{:x} routed to the {} helper",
                name,
                label,
                kind.helper_name(),
            );
        }
        if !import_cases.is_empty() {
            // Walk bytes via guest memory intrinsics rather than importing host `memcmp`
            // so probe harnesses do not zero-stub an extra env import.
            ir.push_str("declare i8 @__remill_read_memory_8(ptr, i64)\n");
            ir.push_str("declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)\n");
            ir.push_str("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)\n");
            ir.push_str("declare void @llvm.memmove.p0.p0.i64(ptr, ptr, i64, i1)\n");
            for intrin in ["trunc", "floor", "ceil", "fabs", "sqrt"] {
                ir.push_str(&format!("declare double @llvm.{intrin}.f64(double)\n"));
                ir.push_str(&format!("declare float @llvm.{intrin}.f32(float)\n"));
            }
        }
        // Mask `%pc` to 32 bits before switching: tail-jump (`br`) PCs carry high-bit region tags
        // while case labels are clean synth addresses (`< 0x10000000`).
        ir.push_str(
            "define ptr @__az_indirect_dispatch(ptr %state, i64 %pc, ptr %memory) {\nentry:\n  \
             %pcm = and i64 %pc, 4294967295\n  switch i64 %pcm, label %unk [\n",
        );
        for (label, _c) in cases {
            ir.push_str(&format!("    i64 {}, label %c{:x}\n", label, label));
        }
        for (label, _kind, _name) in &import_cases {
            ir.push_str(&format!("    i64 {}, label %imp{:x}\n", label, label));
        }
        if tlv_tls_base.is_some() {
            ir.push_str(&format!("    i64 {}, label %tlv\n", AZ_TLV_MAGIC_PC));
        }
        ir.push_str("  ]\n");
        for (label, kind, _name) in &import_cases {
            ir.push_str(&kind.emit_case_block(*label));
        }
        // Emulate macOS TLV getter (`AZ_TLV_MAGIC_PC`): `X0` (State+544) =
        // `tls_base + descriptor.offset` (offset is the third 8-byte field of the 24B descriptor).
        if let Some(base) = tlv_tls_base {
            ir.push_str(&format!(
                "tlv:\n  %x0p = getelementptr inbounds i8, ptr %state, i64 {arg0}\n  %desc = load \
                 i64, ptr %x0p, align 8\n  %offp = add i64 %desc, 16\n  %off = call i64 \
                 @__remill_read_memory_64(ptr %memory, i64 %offp)\n  %res = add i64 %off, {}\n  \
                 store i64 %res, ptr %x0p, align 8\n  ret ptr %memory\n",
                base,
                arg0 = pcs::ARG[0]
            ));
        }
        for (label, c) in cases {
            ir.push_str(&format!(
                "c{label:x}:\n  %r{label:x} = call ptr @sub_{c:x}(ptr %state, i64 %pcm, ptr \
                 %memory)\n  ret ptr %r{label:x}\n",
                label = label,
                c = c
            ));
        }
        // Record unmatched dispatch PCs alongside the hit counter at `0x40158` (262488):
        // last PC at `0x40900`, first PC at `0x409B0`, and a 16-entry ring at `0x409C0`
        // (`0` = unmirrored slot, native addr = untranslated ptr, synth addr = unlifted target).
        ir.push_str(concat!(
            "unk:\n",
            "  %uc = call i32 @__remill_read_memory_32(ptr %memory, i64 262488)\n",
            "  %uc1 = add i32 %uc, 1\n",
            "  %um = call ptr @__remill_write_memory_32(ptr %memory, i64 262488, i32 %uc1)\n",
            "  %pclo = trunc i64 %pcm to i32\n",
            "  %um2 = call ptr @__remill_write_memory_32(ptr %um, i64 264448, i32 %pclo)\n",
            // ring slot = (pre-increment count % 16), so the order of the first 16
            // misses survives regardless of how many follow.
            "  %idx = and i32 %uc, 15\n",
            "  %idx64 = zext i32 %idx to i64\n",
            "  %roff = shl i64 %idx64, 2\n",
            "  %rslot = add i64 264640, %roff\n",
            "  %um3 = call ptr @__remill_write_memory_32(ptr %um2, i64 %rslot, i32 %pclo)\n",
            "  %isfirst = icmp eq i32 %uc, 0\n",
            "  br i1 %isfirst, label %unkfirst, label %unkdone\n",
            "unkfirst:\n",
            "  %um4 = call ptr @__remill_write_memory_32(ptr %um3, i64 264624, i32 %pclo)\n",
            "  br label %unkdone\n",
            "unkdone:\n",
            "  %umr = phi ptr [ %um3, %unk ], [ %um4, %unkfirst ]\n",
        ));
        // Trap on unmatched dispatch when enabled so V8 unwinds to the dispatching caller frame
        // (computed targets like `lea` displacements cannot be grepped from IR). Off by default
        // while benign unmatched dispatches remain.
        let unk_traps = self.settings.unk_trap;
        if unk_traps {
            ir.push_str(
                "  %umt = call ptr @__remill_write_memory_32(ptr %umr, i64 262216, i32 %pclo)\n  \
                 unreachable\n}\n",
            );
            eprintln!(
                "[azul-web]   M12.7: AZ_UNK_TRAP=1 — unmatched dispatches TRAP (stack names the \
                 caller)"
            );
        } else {
            ir.push_str("  ret ptr %umr\n}\n");
        }
        let disp_o = self.scratch_dir.join("az_indirect_dispatch.o");
        if self.use_native_remill() {
            #[cfg(feature = "web-transpiler-static")]
            {
                let obj_bytes = match super::native_remill::compile_to_wasm32_obj(&[ir.as_str()]) {
                    Ok(b) => b,
                    Err(e) => {
                        eprintln!(
                            "[azul-web] M12.7: dispatcher compile FAILED ({}): indirect calls \
                             stay no-op",
                            e.message
                        );
                        return None;
                    }
                };
                if let Err(e) = std::fs::write(&disp_o, &obj_bytes) {
                    eprintln!("[azul-web] M12.7: dispatcher .o write failed: {}", e);
                    return None;
                }
            }
            #[cfg(not(feature = "web-transpiler-static"))]
            return None;
        } else {
            // Subprocess path (the e2e default): retarget the dispatcher
            // IR to wasm32, then opt + llc → .o (same pipeline as
            // `emit_bump_helpers_object`).
            let ir = retarget_to_wasm32(&ir);
            let ll = self.scratch_dir.join("az_indirect_dispatch.ll");
            let opt_ll = self.scratch_dir.join("az_indirect_dispatch.opt.ll");
            if std::fs::write(&ll, &ir).is_err() {
                return None;
            }
            let (opt, llc) = match (self.opt.as_deref(), self.llc.as_deref()) {
                (Some(o), Some(l)) => (o, l),
                _ => {
                    eprintln!("[azul-web] M12.7: opt/llc not found — indirect dispatcher skipped");
                    return None;
                }
            };
            if run_tool(
                opt,
                &["-O2", "-S", ll.to_str()?, "-o", opt_ll.to_str()?],
                "az_indirect_dispatch",
                &self.settings.temp_dir,
            )
            .is_err()
            {
                return None;
            }
            if run_tool(
                llc,
                &[
                    "-mtriple=wasm32-unknown-unknown",
                    "-filetype=obj",
                    "-O2",
                    "-o",
                    disp_o.to_str()?,
                    opt_ll.to_str()?,
                ],
                "az_indirect_dispatch",
                &self.settings.temp_dir,
            )
            .is_err()
            {
                return None;
            }
        }
        eprintln!(
            "[azul-web] M12.7: indirect-call dispatcher emitted ({} dep cases → @__az_dep_)",
            cases.len()
        );
        Some(disp_o)
    }

    /// Collect the deduped canonical-synth addresses of the lifted deps named by
    /// `addrs` (canonical native addrs), for [`Self::emit_indirect_dispatcher_obj`].
    fn dispatcher_csynths(&self, addrs: impl Iterator<Item = usize>) -> Vec<(u64, u64)> {
        let Some(tbl) = symbol_table::get() else {
            return Vec::new();
        };
        // Emit switch cases `(case_label_synth, body_csynth)` targeting `@sub_<body_csynth>`
        // for both raw tail-call targets and canonical `resolve_synth` addresses.
        let addr_set: HashSet<usize> = addrs.collect();
        let mut cs: Vec<(u64, u64)> = Vec::new();
        let mut seen: HashSet<u64> = HashSet::new();
        let mut synthesized_cases = 0usize;
        for &a in &addr_set {
            // `synthesize_text_entry` does not insert into `by_addr`; fall back to image
            // rebases so lifted unsymboled functions still get dispatcher switch cases.
            let (raw, c) = match tbl.lookup(a) {
                Some(e) => (
                    e.synthetic_addr as u64,
                    tbl.resolve_synth(e.synthetic_addr)
                        .unwrap_or(e.synthetic_addr) as u64,
                ),
                None => {
                    let Some(s) = tbl.native_to_synth(a) else {
                        continue;
                    };
                    synthesized_cases += 1;
                    (s as u64, tbl.resolve_synth(s).unwrap_or(s) as u64)
                }
            };
            if c == 0 {
                continue;
            }
            for label in [raw, c] {
                if seen.insert(label) {
                    cs.push((label, c));
                }
            }
            // Also add truncated 32-bit native addresses as alias labels for function pointers
            // stored in mirrored `.DATA_CONST`/vtables, skipping any that collide with synth space.
            let trunc = (a as u64) & 0xFFFF_FFFF;
            if trunc != 0 && !tbl.is_synth_in_image_span(trunc as usize) && seen.insert(trunc) {
                cs.push((trunc, c));
            }
        }
        if synthesized_cases > 0 {
            eprintln!(
                "[azul-web]   M12.7: {} dispatcher case(s) from PDB-gap bodies (no by_addr entry \
                 — would have been silently undispatchable)",
                synthesized_cases,
            );
        }
        cs
    }

    /// Native-only batched transitive lift: pre-walks dependencies via byte scans, batch-lifts
    /// with one `native_remill::lift_batch` call, and compiles/links `.o` files into the wasm.
    #[cfg(feature = "web-transpiler-static")]
    fn lift_with_transitive_deps_batched(
        &self,
        roots: Vec<TransitiveLiftRoot>,
        opts: &LiftOpts,
    ) -> Result<WasmModule, TranspileError> {
        // Caller-tunable closure depth limit (`LiftOpts::max_recursive_depth`).
        let max_recursive_depth = opts.max_recursive_depth;
        // Per-target metadata for the lift + post-process pipeline.
        struct Target {
            name: String,
            addr: usize,
            size: usize,
            sig: CallbackSignature,
            export_as: String,
        }

        let canonical_sig = signature_for_callback_kind("Callback");
        let table = symbol_table::get();

        // BFS pre-walk via bytes-scan. Builds the deduplicated set
        // of (name, addr, size, sig, export_as) without any lift.
        let mut visited: HashSet<usize> = HashSet::new();
        let mut targets: Vec<Target> = Vec::new();
        // Collect `BoundaryImport` canonical addresses reached during BFS for per-fn sharding.
        let mut used_boundaries: HashSet<usize> = HashSet::new();
        // Exact `(native_addr, len)` data ranges scanned across target functions.
        let mut accessed_ranges: HashSet<(usize, usize)> = HashSet::new();
        // Flatten per-root extra exports into the `--export` list (e.g. boundary `sub_<canonical_hex>`).
        let mut extra_exports: Vec<String> = Vec::new();
        for r in &roots {
            extra_exports.extend(r.extra_exports.iter().cloned());
        }
        let mut queue: VecDeque<(String, usize, usize, CallbackSignature, String)> =
            VecDeque::new();
        for r in roots {
            // Canonicalize root addresses through `resolve()` so PLT/tail-shim roots do not
            // collide with dependencies on `sub_<canonical_hex>` at `wasm-ld` time.
            let (canonical_addr, canonical_size) = match table.and_then(|t| t.resolve(r.fn_addr)) {
                Some(entry) => (
                    entry.canonical_addr,
                    if entry.size > 0 {
                        entry.size
                    } else {
                        r.fn_size
                    },
                ),
                None => (r.fn_addr, r.fn_size),
            };
            queue.push_back((
                r.fn_name,
                canonical_addr,
                canonical_size,
                r.sig,
                r.export_as,
            ));
        }
        // Seed callback-struct function-pointer roots (e.g. `GetSystemTimeCallback`) that are
        // invisible to direct branch and `adrp+add` scans.
        if let Some(t) = table {
            for pats in [
                &["azul_core", "task", "Instant"][..],
                &["azul_core", "task", "std_instant"][..],
            ] {
                for (name, addr, size) in t.find_recursable_by_name(pats) {
                    if visited.contains(&addr) {
                        continue;
                    }
                    let size = if size > 0 {
                        size
                    } else {
                        super::LIFT_READ_WINDOW
                    };
                    queue.push_back((
                        name,
                        addr,
                        size,
                        canonical_sig.clone(),
                        format!("__az_dep_{:x}", addr),
                    ));
                }
            }
        }
        while let Some((name, addr, size, sig, export_as)) = queue.pop_front() {
            if !visited.insert(addr) {
                continue;
            }
            if targets.len() >= max_recursive_depth {
                return Err(TranspileError {
                    fn_name: name,
                    reason: format!(
                        "transitive lift exceeded {} functions — runaway recursion?",
                        max_recursive_depth
                    ),
                });
            }
            // Scan this fn's bytes for BL/B targets.
            let bytes_slice = unsafe { std::slice::from_raw_parts(addr as *const u8, size) };
            let mut bl_targets = scan_guest_branch_targets(bytes_slice, addr);
            // Scan `adrp+add` materializations for function pointers reached only via `blr`,
            // filtering through `resolve()` to keep real function entries.
            bl_targets.extend(scan_guest_code_addr_targets(bytes_slice, addr));
            targets.push(Target {
                name: name.clone(),
                addr,
                size,
                sig,
                export_as,
            });
            // Use `resolve()` so PLT/tail-shim addresses chase through to canonical callees.
            let Some(table) = table else {
                continue;
            };
            for dep_addr in bl_targets {
                let Some(entry) = table.resolve(dep_addr) else {
                    continue;
                };
                // Track `BoundaryImport` addresses for separate sharding; keep them undefined here
                // so `--allow-undefined` turns them into env imports wired by `loader.js`.
                if entry.classification.is_boundary_import() {
                    used_boundaries.insert(entry.canonical_addr);
                    continue;
                }
                if !entry.classification.is_recursable() {
                    continue;
                }
                if visited.contains(&entry.canonical_addr) {
                    continue;
                }
                let dep_size = if entry.size > 0 {
                    entry.size
                } else {
                    super::LIFT_READ_WINDOW
                };
                queue.push_back((
                    entry.canonical_name.clone(),
                    entry.canonical_addr,
                    dep_size,
                    canonical_sig.clone(),
                    format!("__az_dep_{:x}", entry.canonical_addr),
                ));
            }
        }

        eprintln!(
            "[azul-web]   transitive (batched): pre-walk discovered {} fns",
            targets.len(),
        );

        // Debug: verify all targets have unique addr — a duplicate
        // would explain "wasm-ld: error: duplicate symbol: sub_<X>"
        // (two .o files defining sub_<canonical_X>).
        if self.settings.remill_debug {
            let mut seen_addrs: HashSet<usize> = HashSet::new();
            for t in &targets {
                if !seen_addrs.insert(t.addr) {
                    eprintln!(
                        "[az_remill_debug] DUPLICATE addr in targets: {} (export_as={}) — would \
                         produce duplicate sub_<{:x}>",
                        t.name, t.export_as, t.addr,
                    );
                }
            }
        }

        // Collect referenced page targets across all targets (including cached objects) for data mirroring.
        let mut accessed_pages: HashSet<usize> = HashSet::new();
        for t in &targets {
            let bytes_slice = unsafe { std::slice::from_raw_parts(t.addr as *const u8, t.size) };
            for page in scan_guest_page_targets(bytes_slice, t.addr) {
                accessed_pages.insert(page);
            }
            // Collect exact `(addr, len)` data ranges read by target bytes.
            for r in scan_guest_data_accesses(bytes_slice, t.addr) {
                accessed_ranges.insert(r);
            }
        }

        // Cache check: split into (cached, to_lift) per target.
        let mut object_paths: Vec<PathBuf> = Vec::with_capacity(targets.len());
        let mut exports: Vec<String> = Vec::with_capacity(targets.len());
        let mut to_lift_idx: Vec<usize> = Vec::new();
        for (i, t) in targets.iter().enumerate() {
            let key = (t.addr, t.export_as.clone());
            let cached = self.object_cache.lock().unwrap().get(&key).cloned();
            if let Some(p) = cached {
                eprintln!(
                    "[azul-web]   transitive[{}/{}]: cached {} addr=0x{:016x}",
                    i + 1,
                    targets.len(),
                    t.name,
                    t.addr,
                );
                object_paths.push(p);
                exports.push(t.export_as.clone());
            } else {
                to_lift_idx.push(i);
            }
        }

        if !to_lift_idx.is_empty() {
            let arch_tag = host_arch_tag().ok_or_else(|| TranspileError {
                fn_name: "transitive-batched".into(),
                reason: "unsupported host architecture".into(),
            })?;
            let bytes_vec: Vec<Vec<u8>> = to_lift_idx
                .iter()
                .map(|&i| {
                    let t = &targets[i];
                    let mut v =
                        unsafe { std::slice::from_raw_parts(t.addr as *const u8, t.size).to_vec() };
                    rewrite_guest_pre_lift(&mut v);
                    // x86/Windows IAT→direct-call resolution (see lift_fn).
                    #[cfg(target_arch = "x86_64")]
                    {
                        let la = symbol_table::get()
                            .and_then(|tab| tab.lookup(t.addr))
                            .map(|e| e.synthetic_addr as u64)
                            .unwrap_or(t.addr as u64);
                        x86_scan::rewrite_iat_calls(&mut v, t.addr, la);
                    }
                    v
                })
                .collect();
            // Lift at synthetic addresses so `adrp+ldr` targets stay in low wasm offsets;
            // native `t.addr` remains the key for caching and symbol resolution.
            let synth_of = |native_addr: usize| -> u64 {
                // Same PDB-gap fallback as the sequential path: a
                // synthesized entry has no by_addr record, but the image
                // rebases still map it.
                symbol_table::get()
                    .and_then(|t| {
                        t.lookup(native_addr)
                            .map(|e| e.synthetic_addr)
                            .or_else(|| t.native_to_synth(native_addr))
                    })
                    .map(|s| s as u64)
                    .unwrap_or(native_addr as u64)
            };
            let items: Vec<(u64, &[u8])> = to_lift_idx
                .iter()
                .zip(bytes_vec.iter())
                .map(|(&i, b)| (synth_of(targets[i].addr), b.as_slice()))
                .collect();
            // Provide `.rodata` jump tables at synth addresses for functions >12 KiB (such as ~73 KiB
            // `CssProperty` matches) so in-process devirtualization decodes all arms exactly;
            // smaller functions stay within the 2 KiB window sweep.
            let extra_data: String = to_lift_idx
                .iter()
                .zip(bytes_vec.iter())
                .filter_map(|(&i, b)| {
                    // Gate exact jump-table `.rodata` to functions >12 KiB to bound `extra_data` size.
                    if b.len() <= 12288 {
                        return None;
                    }
                    let native = targets[i].addr;
                    let s = build_extra_data(b.as_slice(), native, synth_of(native));
                    if s.is_empty() {
                        None
                    } else {
                        Some(s)
                    }
                })
                .collect::<Vec<_>>()
                .join(";");
            let t0 = std::time::Instant::now();
            let per_fn_irs =
                super::native_remill::lift_batch(arch_tag, host_os_tag(), &items, &extra_data)
                    .map_err(|e| TranspileError {
                        fn_name: "transitive-batched".into(),
                        reason: format!("native batched lift: {}", e),
                    })?;
            eprintln!(
                "[azul-web]   transitive (batched): lifted {} items in {:?}",
                to_lift_idx.len(),
                t0.elapsed(),
            );

            // Auto-merge small dependency closures (<= MERGED_AUTO_THRESHOLD fns) into one module
            // before `opt -O2` so SROA promotes `%struct.State` (~70% smaller wasm); larger closures
            // stay on the per-fn `.o` path to avoid inliner bloat.
            // Overrides: `AZ_REMILL_MERGED_COMPILE=1` (force on), `AZ_REMILL_DISABLE_AUTO_MERGE=1` (off).
            const MERGED_AUTO_THRESHOLD: usize = 30;
            let env_force_on = self.settings.merged_compile;
            let env_force_off = self.settings.disable_auto_merge;
            let auto_on = targets.len() <= MERGED_AUTO_THRESHOLD;
            let merged_mode =
                self.use_native_remill() && !env_force_off && (env_force_on || auto_on);
            if merged_mode {
                let merge_t0 = std::time::Instant::now();
                let mut ir_pairs: Vec<(String, String)> = Vec::with_capacity(to_lift_idx.len());
                // `tag_with_alwaysinline_all` asserts in LLVM if the call graph has cycles;
                // auto-enabled only for small DAGs (<= MERGED_AUTO_THRESHOLD) or via
                // `AZ_REMILL_MERGED_ALWAYSINLINE=1`.
                let alwaysinline_all =
                    auto_on || self.settings.merged_alwaysinline;
                eprintln!(
                    "[azul-web]   merged-mode: {} fns (alwaysinline_all={})",
                    targets.len(),
                    alwaysinline_all,
                );
                for (&i, lifted_ir) in to_lift_idx.iter().zip(per_fn_irs.iter()) {
                    let t = &targets[i];
                    let lift_addr = synth_of(t.addr);
                    let (patched, helper) = self.prepare_per_fn_irs(
                        &t.name,
                        t.addr,
                        lift_addr,
                        &t.sig,
                        &t.export_as,
                        lifted_ir,
                        alwaysinline_all,
                    )?;
                    ir_pairs.push((patched, helper));
                }
                let merged_obj = self.compile_merged_transitive_object(&ir_pairs)?;
                eprintln!(
                    "[azul-web]   transitive (merged): compiled {} fns into one .o in {:?}",
                    to_lift_idx.len(),
                    merge_t0.elapsed(),
                );
                object_paths.push(merged_obj);
                // Export only root entries (`targets[0..roots.len()]`); `--gc-sections` strips unused dep wrappers.
                for &i in &to_lift_idx {
                    let t = &targets[i];
                    // Skip `__az_dep_*` internal transitive dependency wrappers from exports.
                    if !t.export_as.starts_with("__az_dep_") {
                        exports.push(t.export_as.clone());
                    }
                }
            } else {
                for (&i, lifted_ir) in to_lift_idx.iter().zip(per_fn_irs.iter()) {
                    let t = &targets[i];
                    let lift_addr = synth_of(t.addr);
                    let obj = self.produce_object_from_lifted_ir(
                        &t.name,
                        t.addr,
                        lift_addr,
                        &t.sig,
                        &t.export_as,
                        lifted_ir,
                    )?;
                    self.object_cache
                        .lock()
                        .unwrap()
                        .insert((t.addr, t.export_as.clone()), obj.clone());
                    object_paths.push(obj);
                    // Export only user-facing roots; internal `__az_dep_<addr>` wrappers are stripped by `--gc-sections`.
                    if !t.export_as.starts_with("__az_dep_") {
                        exports.push(t.export_as.clone());
                    }
                }
            }
        }

        // Append deduplicated per-root extra exports (e.g. boundary `sub_<canonical_hex>`).
        for extra in &extra_exports {
            if !exports.iter().any(|e| e == extra) {
                exports.push(extra.clone());
            }
        }
        // Append caller-supplied passthrough exports (e.g. bump helpers in `extra_objects`).
        for extra in &opts.extra_exports_passthrough {
            if !exports.iter().any(|e| e == extra) {
                exports.push(extra.clone());
            }
        }
        // Append caller-supplied prelinked objects (e.g. `bump_helpers.o`).
        for obj in &opts.extra_objects {
            object_paths.push(obj.clone());
        }

        eprintln!(
            "[azul-web] transitive lift complete (batched): {} functions, {} unique exports",
            targets.len(),
            exports.len(),
        );

        // Debug: log any duplicate paths (same .o file in object_paths
        // twice would explain a wasm-ld "duplicate symbol" error).
        if self.settings.remill_debug {
            let mut seen: HashSet<PathBuf> = HashSet::new();
            for p in &object_paths {
                if !seen.insert(p.clone()) {
                    eprintln!(
                        "[az_remill_debug] DUPLICATE .o path in link: {}",
                        p.display()
                    );
                }
            }
            eprintln!(
                "[az_remill_debug] link: {} paths, {} unique",
                object_paths.len(),
                seen.len(),
            );
        }

        // Emit indirect-call dispatcher for the per-fn path (`AZ_NO_INDIRECT_DISPATCH=1` skips;
        // unused in merged mode where `@sub_<hex>` are inlined).
        {
            let env_force_on_d = self.settings.merged_compile;
            let env_force_off_d = self.settings.disable_auto_merge;
            let merged_d = self.use_native_remill()
                && !env_force_off_d
                && (env_force_on_d || targets.len() <= 30);
            if !merged_d && !self.settings.no_indirect_dispatch {
                let cs = self.dispatcher_csynths(targets.iter().map(|t| t.addr));
                if let Some(o) = self.emit_indirect_dispatcher_obj(&cs) {
                    object_paths.push(o);
                    if !exports.iter().any(|e| e == "__az_indirect_dispatch") {
                        exports.push("__az_indirect_dispatch".to_string());
                    }
                }
            }
        }

        let bytes = self.link_objects_to_wasm(
            &object_paths,
            &exports,
            &opts.output_stem,
            opts.memory_mode,
            &accessed_pages,
            &accessed_ranges,
        )?;
        let mut boundaries: Vec<usize> = used_boundaries.into_iter().collect();
        boundaries.sort_unstable();
        if !boundaries.is_empty() {
            eprintln!(
                "[azul-web] transitive lift (batched): used {} boundary imports",
                boundaries.len(),
            );
        }
        Ok(WasmModule {
            content_hash: super::fnv1a64_hex(&bytes),
            bytes,
            exports,
            imports_from_mini: Vec::new(),
            used_boundaries: boundaries,
        })
    }
}

impl Drop for RemillTranspiler {
    fn drop(&mut self) {
        // Delete scratch files (~18 MiB per 146-fn layout lift) on drop unless `keep_scratch` is set.
        if self.settings.keep_scratch {
            eprintln!(
                "[azul-web] RemillTranspiler drop: keeping scratch dir {} \
                 (AZ_REMILL_KEEP_SCRATCH=1)",
                self.scratch_dir.display(),
            );
            return;
        }
        if self.scratch_dir.exists() {
            if let Err(e) = std::fs::remove_dir_all(&self.scratch_dir) {
                eprintln!(
                    "[azul-web] RemillTranspiler drop: failed to wipe scratch dir {}: {}",
                    self.scratch_dir.display(),
                    e,
                );
            }
        }
    }
}

/// Counter handing out unique stack-base offsets (`STACK_BASE_FIRST + slot * STACK_BASE_STRIDE`)
/// to each non-mini wasm module.
///
/// Because per-callback wasms share linear memory with mini, unique 128 KiB slots above
/// `STACK_BASE_FIRST` prevent stack frames from overwriting mini's active state across indirect calls.
static NEXT_NON_MINI_STACK_SLOT: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);

const STACK_BASE_FIRST: u32 = 192 * 1024; // 192 KiB
const STACK_BASE_STRIDE: u32 = 128 * 1024; // 128 KiB / wasm
// Note: layout callback OOBs on struct literals (`AzColorU`, padding/border by value) are
// HFA/by-value lowering issues rather than stack overflow; 192 KiB / 128 KiB is sufficient.

/// Patch `global[0]` (stack pointer) in every wasm module so mini and each callback module get
/// non-overlapping stack regions above 192 KiB, keeping `[0..64 KiB]` free for low-32 data mirrors.
///
/// Best-effort: returns silently on wasm format mismatch (self-contained modules still run,
/// though cross-module calls could overlap stacks).
fn relocate_stack_if_non_mini(wasm: &mut Vec<u8>, memory_mode: MemoryMode, output_stem: &str) {
    let _ = memory_mode;
    let slot = NEXT_NON_MINI_STACK_SLOT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let new_sp = STACK_BASE_FIRST + slot * STACK_BASE_STRIDE;
    match patch_wasm_sp_init(wasm, new_sp) {
        Ok(old_sp) => {
            eprintln!(
                "[azul-web] M9-3: relocated stack for {} (slot {}): SP {} → {}",
                output_stem, slot, old_sp, new_sp,
            );
        }
        Err(e) => {
            eprintln!(
                "[azul-web] M9-3: failed to patch SP for {} (slot {}): {} — cross-module calls \
                 into this wasm may corrupt mini's stack",
                output_stem, slot, e,
            );
        }
    }
}

/// Inject user-binary `__cstring` / `__const` / `__data` sections into `mini.wasm` at
/// low-32-truncated offsets for lifted `adrp + ldr/add` loads (best-effort on format mismatch).
#[cfg(feature = "web-transpiler")]
fn inject_user_binary_data_segments(
    wasm: &mut Vec<u8>,
    accessed_pages: &std::collections::HashSet<usize>,
    accessed_ranges: &std::collections::HashSet<(usize, usize)>,
    output_stem: &str,
    settings: &WebLiftSettings,
) {
    // Mirror only the 4 KiB pages referenced by lifted `adrp` instructions (typically a few hundred
    // KiB per callback rather than ~27 MiB of untouched libazul constant/string tables).
    let table = match super::symbol_table::get() {
        Some(t) => t,
        None => return,
    };
    // Force-mirror all pages of the embedded fallback font: dynamic table indexing bypasses
    // `adrp` static range scans and would otherwise read zeroed pages during font shaping.
    let mut accessed_pages_owned = accessed_pages.clone();
    {
        let (font_ptr, font_len) = super::eventloop::az_web_fallback_font_native();
        if font_ptr != 0 && font_len != 0 {
            let mut p = font_ptr & !0xFFF;
            let end = font_ptr.saturating_add(font_len);
            let mut added = 0usize;
            while p < end {
                if accessed_pages_owned.insert(p) {
                    added += 1;
                }
                p += 4096;
            }
            // Log `native_to_synth` for the font's header and head-table pages (`None` means out of tracked span).
            let base = font_ptr & !0xFFF;
            let syn_first = table.native_to_synth(base);
            let syn_p22 = table.native_to_synth(base + 22 * 4096);
            eprintln!(
                "[azul-web] FONT-MIRROR: forced {} font pages (ptr=0x{:x} len={}) into {} mirror \
                 set; synth(first)={:?} synth(p22)={:?}",
                added, font_ptr, font_len, output_stem, syn_first, syn_p22,
            );
        }
    }
    // `AZ_FORCE_MIRROR_VMADDRS=<comma vmaddrs>`: force-mirror candidate `EMPTY_GROUP` pages
    // so empty hashbrown control scans read `0xFF` instead of looping on `0x00`.
    if let Some(forced) = settings.force_mirror_vmaddrs.as_deref() {
        let mut dylib_nb: Option<usize> = None;
        for r in table.image_rebases() {
            if r.path.contains("libazul") {
                dylib_nb = Some(r.native_base);
                break;
            }
        }
        if let Some(nb) = dylib_nb {
            for v in forced.split(',') {
                let v = v.trim();
                if v.is_empty() {
                    continue;
                }
                if let Ok(vmaddr) = usize::from_str_radix(v.trim_start_matches("0x"), 16) {
                    let np = nb.wrapping_add(vmaddr) & !0xFFF;
                    let added = accessed_pages_owned.insert(np);
                    eprintln!(
                        "[azul-web] AZ_FORCE_MIRROR: vmaddr=0x{:x} → native_page=0x{:x} \
                         (nb=0x{:x}) added={} synth={:?}",
                        vmaddr,
                        np,
                        nb,
                        added,
                        table.native_to_synth(np),
                    );
                }
            }
        } else {
            eprintln!("[azul-web] AZ_FORCE_MIRROR: no libazul image rebase found");
        }
    }
    // Seed TLV mirror ranges here where every module's mirror passes and `table` is initialized.
    let mut accessed_ranges_owned = accessed_ranges.clone();
    seed_tlv_mirror_ranges(table, &mut accessed_pages_owned, &mut accessed_ranges_owned);
    let mut segments = collect_synth_data_pages(
        table,
        &accessed_pages_owned,
        &accessed_ranges_owned,
        settings,
    );
    // Mirror hashbrown `EMPTY_GROUP` statics as precise all-0xFF segments appended last
    // (last-write-wins) so unmirrored control bytes do not read as `0x00` and loop `RawIterRange`,
    // without triggering whole-page false-positive pointer translation.
    {
        let eg = super::symbol_table::find_hashbrown_empty_group_ranges();
        let mut appended = 0usize;
        let mut bytes = 0usize;
        // Log native/synth/truncated addresses for each `EMPTY_GROUP` run to cross-check `AZ_READ_TRACE`.
        let eg_trace = settings.empty_group_trace;
        for &(target, len) in eg {
            if let Some(synth) = table.native_to_synth(target) {
                segments.push((synth as u32, vec![0xFFu8; len]));
                appended += 1;
                bytes += len;
                if eg_trace {
                    eprintln!(
                        "[azul-web] EG-RUN {}: native=0x{:x} synth=0x{:x} trunc=0x{:x} len={}",
                        output_stem,
                        target,
                        synth,
                        (target as u64) & 0xFFFF_FFFF,
                        len,
                    );
                }
            }
        }
        if appended > 0 {
            eprintln!(
                "[azul-web] EMPTY_GROUP-AUTO ({}): mirrored {} hashbrown all-0xFF const run(s) as \
                 precise segments ({} bytes)",
                output_stem, appended, bytes,
            );
        }
    }
    if segments.is_empty() {
        eprintln!(
            "[azul-web] M9-after-review: 0 data pages to mirror in {} (accessed_pages set is \
             empty or no pages fall in tracked images)",
            output_stem,
        );
        return;
    }
    // Follow one level of data pointers in mirrored const tables (e.g. `fmt::Arguments` slices)
    // so pointed-to tables are mirrored, then rewrite embedded native function pointers to synth
    // addresses matching `__az_indirect_dispatch` switch labels.
    {
        let mut extra: Vec<(u32, Vec<u8>)> = Vec::new();
        let mut seen: std::collections::HashSet<usize> = std::collections::HashSet::new();
        const FOLLOW_WINDOW: usize = 128;
        const MAX_FOLLOW: usize = 4096;
        for (off, bytes) in segments.iter() {
            let mut i = ((8 - (*off as usize % 8)) % 8) as usize;
            while i + 8 <= bytes.len() && extra.len() < MAX_FOLLOW {
                let v = u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap()) as usize;
                i += 8;
                if v <= 0x1_0000 || table.resolve(v).is_some() {
                    continue; // not a pointer, or already a known code/symbol addr
                }
                let Some(img) = table
                    .image_rebases()
                    .iter()
                    .find(|r| v >= r.native_base && v < r.native_end)
                else {
                    continue;
                };
                let base = v & !7usize; // 8-align the table start
                if !seen.insert(base) {
                    continue;
                }
                let end = base.saturating_add(FOLLOW_WINDOW).min(img.native_end);
                if end < base + 8 {
                    continue;
                }
                let Some(synth) = table.native_to_synth(base) else {
                    continue;
                };
                // SAFETY: [base, end) ⊂ a loaded image, mapped for the process lifetime.
                let data =
                    unsafe { core::slice::from_raw_parts(base as *const u8, end - base) }.to_vec();
                extra.push((synth as u32, data));
            }
        }
        if !extra.is_empty() {
            eprintln!(
                "[azul-web] data-mirror ({}): +{} transitively-referenced const table(s)",
                output_stem,
                extra.len(),
            );
            segments.extend(extra);
        }
    }
    {
        use crate::web::symbol_table::SymKind;
        let mut rewritten = 0usize;
        let mut rewritten_data = 0usize;
        for (off, bytes) in segments.iter_mut() {
            // Align probes to the segment's absolute synth address rather than buffer index 0.
            let mut i = ((8 - (*off as usize % 8)) % 8) as usize;
            while i + 8 <= bytes.len() {
                let v = u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap()) as usize;
                // Cheap reject before the map lookup: real code addresses are large.
                if v > 0x1_0000 {
                    if let Some(e) = table.resolve(v) {
                        if matches!(e.kind, SymKind::Function) {
                            if let Some(s) = table.native_to_synth(e.canonical_addr) {
                                bytes[i..i + 8].copy_from_slice(&(s as u64).to_le_bytes());
                                rewritten += 1;
                            }
                        }
                    } else if let Some(s) = table.native_to_synth(v) {
                        // Also translate `.rdata` data pointers (e.g. `&str` slices and hashbrown
                        // `RawTable` `ctrl -> &EMPTY_GROUP`) to synth offsets; already-translated
                        // small synth offsets lie outside every native image range.
                        bytes[i..i + 8].copy_from_slice(&(s as u64).to_le_bytes());
                        rewritten_data += 1;
                    }
                }
                i += 8;
            }
        }
        if rewritten > 0 || rewritten_data > 0 {
            eprintln!(
                "[azul-web] data-mirror ({}): rewrote {} embedded code pointer(s) + {} data \
                 pointer(s) native→synth",
                output_stem, rewritten, rewritten_data,
            );
        }
    }
    let total_bytes: usize = segments.iter().map(|(_, b)| b.len()).sum();
    let pre_len = wasm.len();
    match patch_wasm_add_data_segments(wasm, &segments) {
        Ok(added) => {
            eprintln!(
                "[azul-web] M9-after-review: {} mirrored {} data pages ({} bytes total, {:.2} \
                 MiB) → wasm {} → {} bytes",
                output_stem,
                added,
                total_bytes,
                total_bytes as f64 / 1024.0 / 1024.0,
                pre_len,
                wasm.len(),
            );
        }
        Err(e) => {
            eprintln!(
                "[azul-web] M9-after-review: failed to inject data segments into {} ({} bytes): \
                 {} — lifted const reads will see zero bytes",
                output_stem, total_bytes, e,
            );
        }
    }
}

/// Synthetic PC written into mirrored macOS TLV descriptor `thunk` fields so indirect
/// dispatch (`and pc, 0xFFFFFFFF`) emulates `X0 = tls_base_low32 + descriptor.offset`
/// in single-threaded wasm memory. Chosen above the image synth band (`< ~0x10000000`)
/// and guarded by `is_synth_in_image_span` in `dispatcher_csynths`.
#[cfg(feature = "web-transpiler")]
const AZ_TLV_MAGIC_PC: u64 = 0xA271_C0DE;

/// Opaque non-zero token returned for `GetProcessHeap`; ignored by the `Heap*` intercepts
/// below and chosen distinctly for memory-dump visibility.
#[cfg(feature = "web-transpiler")]
const AZ_FAKE_HEAP_HANDLE: u64 = 0x00A2_0000;

/// Win32 import emulation modes for the dispatcher.
/// Argument indices follow Win64 ABI (e.g., `HeapAlloc` size is `ARG[2]`, not `ARG[0]`).
#[cfg(feature = "web-transpiler")]
#[derive(Copy, Clone, PartialEq, Eq)]
enum ImportIntercept {
    /// `GetProcessHeap()` -> fixed non-zero token.
    ProcessHeap,
    /// `HeapAlloc(hHeap, dwFlags, dwBytes)` / `RtlAllocateHeap` -- size in `ARG[2]`.
    HeapAlloc,
    /// `HeapFree(hHeap, dwFlags, lpMem)` / `RtlFreeHeap` -- no-op under bump allocation.
    HeapFree,
    /// `HeapReAlloc(hHeap, dwFlags, lpMem, dwBytes)` / `RtlReAllocateHeap` --
    /// old pointer in `ARG[2]`, new size in `ARG[3]`.
    HeapReAlloc,
    /// `memcmp(a, b, n)`.
    Memcmp,
    /// `memcpy` / `memmove(dst, src, n)`.
    Memmove,
    /// `memset(dst, c, n)`.
    Memset,
    /// Single-argument `ucrtbase` CRT float math call (`XMM0 -> XMM0`) lowering to a single
    /// wasm instruction (`(llvm_intrinsic_stem, is_f32)` for `f64` and `f32` exports).
    F64Unary(&'static str, bool),
}

#[cfg(feature = "web-transpiler")]
impl ImportIntercept {
    fn helper_name(self) -> &'static str {
        match self {
            ImportIntercept::ProcessHeap => "fixed-heap-handle",
            ImportIntercept::HeapAlloc => "bump-alloc",
            ImportIntercept::HeapFree => "bump-dealloc (no-op)",
            ImportIntercept::HeapReAlloc => "bump-realloc",
            ImportIntercept::Memcmp => "memcmp",
            ImportIntercept::Memmove => "memmove",
            ImportIntercept::Memset => "memset",
            ImportIntercept::F64Unary(n, _) => n,
        }
    }

    /// The dispatcher switch-case block. Emitted inline rather than as a
    /// separate `define` so the whole intercept stays inside the one module
    /// the dispatcher already builds and links.
    fn emit_case_block(self, label: u64) -> String {
        let l = format!("{:x}", label);
        let (a0, a1, a2, a3) = (pcs::ARG[0], pcs::ARG[1], pcs::ARG[2], pcs::ARG[3]);
        let ret = pcs::RET;
        // Bump-heap runtime slots, matching the BumpAlloc helper bodies:
        // cursor u32 @0x40020 (262176), last-size @0x40030, count @0x40038.
        const CURSOR: u64 = 262176;
        match self {
            ImportIntercept::ProcessHeap => format!(
                "imp{l}:\n  %hp{l} = getelementptr inbounds i8, ptr %state, i64 {ret}\n  store \
                 i64 {handle}, ptr %hp{l}, align 8\n  ret ptr %memory\n",
                l = l,
                ret = ret,
                handle = AZ_FAKE_HEAP_HANDLE,
            ),
            ImportIntercept::HeapFree => format!(
                // Bump-only: never reuses a region, so a free is a no-op.
                // HeapFree returns BOOL; a zero would read as failure.
                "imp{l}:\n  %fp{l} = getelementptr inbounds i8, ptr %state, i64 {ret}\n  store \
                 i64 1, ptr %fp{l}, align 8\n  ret ptr %memory\n",
                l = l,
                ret = ret,
            ),
            ImportIntercept::HeapAlloc => format!(
                "imp{l}:\n\x20 %szp{l} = getelementptr inbounds i8, ptr %state, i64 {a2}\n\x20 \
                 %sz{l} = load i64, ptr %szp{l}, align 8\n\x20 %sza{l} = add i64 %sz{l}, 7\n\x20 \
                 %szal{l} = and i64 %sza{l}, -8\n\x20 %old{l} = load i32, ptr inttoptr (i64 {cur} \
                 to ptr), align 4\n\x20 %old64{l} = zext i32 %old{l} to i64\n\x20 %new64{l} = add \
                 i64 %old64{l}, %szal{l}\n\x20 %new{l} = trunc i64 %new64{l} to i32\n\x20 store \
                 i32 %new{l}, ptr inttoptr (i64 {cur} to ptr), align 4\n\x20 %rp{l} = \
                 getelementptr inbounds i8, ptr %state, i64 {ret}\n\x20 store i64 %old64{l}, ptr \
                 %rp{l}, align 8\n\x20 %dst{l} = inttoptr i32 %old{l} to ptr\n\x20 call void \
                 @llvm.memset.p0.i64(ptr %dst{l}, i8 0, i64 %szal{l}, i1 false)\n\x20 ret ptr \
                 %memory\n",
                l = l,
                a2 = a2,
                cur = CURSOR,
                ret = ret,
            ),
            ImportIntercept::HeapReAlloc => format!(
                // Copy `new_size` bytes from the old block (old size is unavailable; trailing reads
                // touch bump memory, and a null old pointer behaves like alloc).
                "imp{l}:\n\x20 %opp{l} = getelementptr inbounds i8, ptr %state, i64 {a2}\n\x20 \
                 %op{l} = load i64, ptr %opp{l}, align 8\n\x20 %szp{l} = getelementptr inbounds \
                 i8, ptr %state, i64 {a3}\n\x20 %sz{l} = load i64, ptr %szp{l}, align 8\n\x20 \
                 %sza{l} = add i64 %sz{l}, 7\n\x20 %szal{l} = and i64 %sza{l}, -8\n\x20 %old{l} = \
                 load i32, ptr inttoptr (i64 {cur} to ptr), align 4\n\x20 %old64{l} = zext i32 \
                 %old{l} to i64\n\x20 %new64{l} = add i64 %old64{l}, %szal{l}\n\x20 %new{l} = \
                 trunc i64 %new64{l} to i32\n\x20 store i32 %new{l}, ptr inttoptr (i64 {cur} to \
                 ptr), align 4\n\x20 %rp{l} = getelementptr inbounds i8, ptr %state, i64 \
                 {ret}\n\x20 store i64 %old64{l}, ptr %rp{l}, align 8\n\x20 %dst{l} = inttoptr \
                 i32 %old{l} to ptr\n\x20 %isnull{l} = icmp eq i64 %op{l}, 0\n\x20 br i1 \
                 %isnull{l}, label %imp_zero_{l}, label %imp_copy_{l}\nimp_copy_{l}:\n\x20 \
                 %op32{l} = trunc i64 %op{l} to i32\n\x20 %src{l} = inttoptr i32 %op32{l} to \
                 ptr\n\x20 call void @llvm.memmove.p0.p0.i64(ptr %dst{l}, ptr %src{l}, i64 \
                 %szal{l}, i1 false)\n\x20 ret ptr %memory\nimp_zero_{l}:\n\x20 call void \
                 @llvm.memset.p0.i64(ptr %dst{l}, i8 0, i64 %szal{l}, i1 false)\n\x20 ret ptr \
                 %memory\n",
                l = l,
                a2 = a2,
                a3 = a3,
                cur = CURSOR,
                ret = ret,
            ),
            ImportIntercept::Memmove | ImportIntercept::Memset => {
                let is_set = self == ImportIntercept::Memset;
                let mid = if is_set {
                    format!(
                        "\x20 %c{l} = load i64, ptr %bp{l}, align 8\n\x20 %c8{l} = trunc i64 \
                         %c{l} to i8\n\x20 call void @llvm.memset.p0.i64(ptr %dst{l}, i8 %c8{l}, \
                         i64 %n{l}, i1 false)\n",
                        l = l,
                    )
                } else {
                    format!(
                        "\x20 %b32{l} = load i64, ptr %bp{l}, align 8\n\x20 %b32t{l} = trunc i64 \
                         %b32{l} to i32\n\x20 %src{l} = inttoptr i32 %b32t{l} to ptr\n\x20 call \
                         void @llvm.memmove.p0.p0.i64(ptr %dst{l}, ptr %src{l}, i64 %n{l}, i1 \
                         false)\n",
                        l = l,
                    )
                };
                format!(
                    "imp{l}:\n\x20 %ap{l} = getelementptr inbounds i8, ptr %state, i64 {a0}\n\x20 \
                     %a{l} = load i64, ptr %ap{l}, align 8\n\x20 %a32{l} = trunc i64 %a{l} to \
                     i32\n\x20 %dst{l} = inttoptr i32 %a32{l} to ptr\n\x20 %bp{l} = getelementptr \
                     inbounds i8, ptr %state, i64 {a1}\n\x20 %np{l} = getelementptr inbounds i8, \
                     ptr %state, i64 {a2}\n\x20 %n{l} = load i64, ptr %np{l}, align 8\n{mid}\x20 \
                     %rp{l} = getelementptr inbounds i8, ptr %state, i64 {ret}\n\x20 store i64 \
                     %a{l}, ptr %rp{l}, align 8\n\x20 ret ptr %memory\n",
                    l = l,
                    a0 = a0,
                    a1 = a1,
                    a2 = a2,
                    ret = ret,
                    mid = mid,
                )
            }
            ImportIntercept::F64Unary(intrin, is_f32) => format!(
                // Lower `XMM0 -> XMM0` via `llvm.{trunc,floor,ceil,fabs,sqrt}` without adding env imports.
                "imp{l}:\n\x20 %xp{l} = getelementptr inbounds i8, ptr %state, i64 {x0}\n\x20 \
                 %xv{l} = load {ty}, ptr %xp{l}, align {al}\n\x20 %xr{l} = call {ty} \
                 @llvm.{intrin}.{sfx}({ty} %xv{l})\n\x20 store {ty} %xr{l}, ptr %xp{l}, align \
                 {al}\n\x20 ret ptr %memory\n",
                l = l,
                x0 = pcs::XMM[0],
                intrin = intrin,
                ty = if is_f32 { "float" } else { "double" },
                sfx = if is_f32 { "f32" } else { "f64" },
                al = if is_f32 { 4 } else { 8 },
            ),
            ImportIntercept::Memcmp => format!(
                // Byte loop over guest memory intrinsics to avoid adding a host `memcmp` env import.
                "imp{l}:\n\x20 %ap{l} = getelementptr inbounds i8, ptr %state, i64 {a0}\n\x20 \
                 %a{l} = load i64, ptr %ap{l}, align 8\n\x20 %bp{l} = getelementptr inbounds i8, \
                 ptr %state, i64 {a1}\n\x20 %b{l} = load i64, ptr %bp{l}, align 8\n\x20 %np{l} = \
                 getelementptr inbounds i8, ptr %state, i64 {a2}\n\x20 %n{l} = load i64, ptr \
                 %np{l}, align 8\n\x20 br label %imp_loop_{l}\nimp_loop_{l}:\n\x20 %i{l} = phi \
                 i64 [ 0, %imp{l} ], [ %i1{l}, %imp_next_{l} ]\n\x20 %done{l} = icmp uge i64 \
                 %i{l}, %n{l}\n\x20 br i1 %done{l}, label %imp_eq_{l}, label \
                 %imp_body_{l}\nimp_body_{l}:\n\x20 %aa{l} = add i64 %a{l}, %i{l}\n\x20 %ba{l} = \
                 add i64 %b{l}, %i{l}\n\x20 %va{l} = call i8 @__remill_read_memory_8(ptr %memory, \
                 i64 %aa{l})\n\x20 %vb{l} = call i8 @__remill_read_memory_8(ptr %memory, i64 \
                 %ba{l})\n\x20 %same{l} = icmp eq i8 %va{l}, %vb{l}\n\x20 br i1 %same{l}, label \
                 %imp_next_{l}, label %imp_diff_{l}\nimp_next_{l}:\n\x20 %i1{l} = add i64 %i{l}, \
                 1\n\x20 br label %imp_loop_{l}\nimp_diff_{l}:\n\x20 %za{l} = zext i8 %va{l} to \
                 i32\n\x20 %zb{l} = zext i8 %vb{l} to i32\n\x20 %d{l} = sub i32 %za{l}, \
                 %zb{l}\n\x20 br label %imp_store_{l}\nimp_eq_{l}:\n\x20 br label \
                 %imp_store_{l}\nimp_store_{l}:\n\x20 %res{l} = phi i32 [ %d{l}, %imp_diff_{l} ], \
                 [ 0, %imp_eq_{l} ]\n\x20 %res64{l} = sext i32 %res{l} to i64\n\x20 %rp{l} = \
                 getelementptr inbounds i8, ptr %state, i64 {ret}\n\x20 store i64 %res64{l}, ptr \
                 %rp{l}, align 8\n\x20 ret ptr %memory\n",
                l = l,
                a0 = a0,
                a1 = a1,
                a2 = a2,
                ret = ret,
            ),
        }
    }
}

/// Resolve intercepted Win32 imports in the host process (matching the mirrored IAT) masked
/// to 32 bits; drops labels that collide with existing cases or synth space.
#[cfg(all(feature = "web-transpiler", target_os = "windows"))]
fn intercepted_import_labels(cases: &[(u64, u64)]) -> Vec<(u64, ImportIntercept, String)> {
    extern "system" {
        fn GetModuleHandleA(name: *const u8) -> *mut core::ffi::c_void;
        fn GetProcAddress(
            module: *mut core::ffi::c_void,
            name: *const u8,
        ) -> *mut core::ffi::c_void;
    }
    const WANTED: &[(&str, &str, ImportIntercept)] = &[
        (
            "KERNEL32.DLL\0",
            "GetProcessHeap\0",
            ImportIntercept::ProcessHeap,
        ),
        ("KERNEL32.DLL\0", "HeapAlloc\0", ImportIntercept::HeapAlloc),
        ("KERNEL32.DLL\0", "HeapFree\0", ImportIntercept::HeapFree),
        (
            "KERNEL32.DLL\0",
            "HeapReAlloc\0",
            ImportIntercept::HeapReAlloc,
        ),
        (
            "ntdll.dll\0",
            "RtlAllocateHeap\0",
            ImportIntercept::HeapAlloc,
        ),
        ("ntdll.dll\0", "RtlFreeHeap\0", ImportIntercept::HeapFree),
        (
            "ntdll.dll\0",
            "RtlReAllocateHeap\0",
            ImportIntercept::HeapReAlloc,
        ),
        ("VCRUNTIME140.dll\0", "memcmp\0", ImportIntercept::Memcmp),
        ("VCRUNTIME140.dll\0", "memcpy\0", ImportIntercept::Memmove),
        ("VCRUNTIME140.dll\0", "memmove\0", ImportIntercept::Memmove),
        ("VCRUNTIME140.dll\0", "memset\0", ImportIntercept::Memset),
        // `ucrtbase` math intrinsics: only route ops with exact single-instruction wasm semantics
        // (`pow`/`exp`/`log`/`fmod` and `round` -- whose half-away-from-zero differs from
        // `f64.nearest` -- are left out).
        (
            "ucrtbase.dll\0",
            "trunc\0",
            ImportIntercept::F64Unary("trunc", false),
        ),
        (
            "ucrtbase.dll\0",
            "floor\0",
            ImportIntercept::F64Unary("floor", false),
        ),
        (
            "ucrtbase.dll\0",
            "ceil\0",
            ImportIntercept::F64Unary("ceil", false),
        ),
        (
            "ucrtbase.dll\0",
            "fabs\0",
            ImportIntercept::F64Unary("fabs", false),
        ),
        (
            "ucrtbase.dll\0",
            "sqrt\0",
            ImportIntercept::F64Unary("sqrt", false),
        ),
        // The f32 forms are separate exports and the guest calls them directly:
        // auditing a real bundle turned up floorf/ceilf alongside floor. Same
        // single-instruction rule, on `float` (XMM0's low half).
        (
            "ucrtbase.dll\0",
            "truncf\0",
            ImportIntercept::F64Unary("trunc", true),
        ),
        (
            "ucrtbase.dll\0",
            "floorf\0",
            ImportIntercept::F64Unary("floor", true),
        ),
        (
            "ucrtbase.dll\0",
            "ceilf\0",
            ImportIntercept::F64Unary("ceil", true),
        ),
        (
            "ucrtbase.dll\0",
            "fabsf\0",
            ImportIntercept::F64Unary("fabs", true),
        ),
        (
            "ucrtbase.dll\0",
            "sqrtf\0",
            ImportIntercept::F64Unary("sqrt", true),
        ),
    ];
    let table = symbol_table::get();
    let mut used: HashSet<u64> = cases.iter().map(|(l, _)| *l).collect();
    let mut out = Vec::new();
    for (dll, func, kind) in WANTED {
        // SAFETY: both strings are NUL-terminated literals; a module that is
        // not loaded yields a null handle, which GetProcAddress rejects.
        let addr = unsafe {
            let m = GetModuleHandleA(dll.as_ptr());
            if m.is_null() {
                continue;
            }
            GetProcAddress(m, func.as_ptr())
        };
        if addr.is_null() {
            continue;
        }
        let label = (addr as usize as u64) & 0xFFFF_FFFF;
        if label == 0 || !used.insert(label) {
            continue;
        }
        if table
            .map(|t| t.is_synth_in_image_span(label as usize))
            .unwrap_or(false)
        {
            continue;
        }
        out.push((
            label,
            *kind,
            format!(
                "{}!{}",
                dll.trim_end_matches('\0'),
                func.trim_end_matches('\0')
            ),
        ));
    }
    out
}

#[cfg(all(feature = "web-transpiler", not(target_os = "windows")))]
fn intercepted_import_labels(_cases: &[(u64, u64)]) -> Vec<(u64, ImportIntercept, String)> {
    Vec::new()
}

/// Seed `__thread_vars` descriptors and `__thread_data` ranges so TLV `offset` fields
/// at `descriptor + 16` mirror alongside rewritten [`AZ_TLV_MAGIC_PC`] thunk slots.
#[cfg(feature = "web-transpiler")]
fn seed_tlv_mirror_ranges(
    table: &super::symbol_table::SymbolTable,
    accessed_pages: &mut std::collections::HashSet<usize>,
    accessed_ranges: &mut std::collections::HashSet<(usize, usize)>,
) {
    let mut seeded = 0usize;
    for r in table.tlv_regions() {
        for (start, size) in [(r.vars_start, r.vars_size), (r.tls_base, r.tls_data_size)] {
            if size == 0 {
                continue;
            }
            accessed_ranges.insert((start, size));
            let mut p = start & !0xFFF;
            while p < start + size {
                accessed_pages.insert(p);
                p += 0x1000;
            }
            seeded += 1;
        }
    }
    if seeded > 0 {
        eprintln!(
            "[azul-web] TLV: seeded {} thread-local section range(s) into the mirror \
             (tls_base_synth={:?})",
            seeded,
            table.tlv_tls_base_synth(),
        );
    }
}

#[cfg(feature = "web-transpiler")]
fn collect_synth_data_pages(
    table: &super::symbol_table::SymbolTable,
    accessed_pages: &std::collections::HashSet<usize>,
    accessed_ranges: &std::collections::HashSet<(usize, usize)>,
    settings: &WebLiftSettings,
) -> Vec<(u32, Vec<u8>)> {
    const PAGE_SIZE: usize = 4096;
    let mut out: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut translated_total = 0usize;
    let mut skipped: usize = 0;
    // Mirror only precise accessed byte ranges per page when available (>90% size reduction),
    // falling back to whole-page mirroring otherwise.
    let mut ranges_by_page: std::collections::HashMap<usize, Vec<(usize, usize)>> =
        std::collections::HashMap::new();
    for (addr, len) in accessed_ranges {
        let page = addr & !0xFFF;
        ranges_by_page.entry(page).or_default().push((*addr, *len));
        // Range may straddle a page boundary — credit the next page too.
        let end = addr.wrapping_add(*len).saturating_sub(1);
        let end_page = end & !0xFFF;
        if end_page != page {
            ranges_by_page
                .entry(end_page)
                .or_default()
                .push((*addr, *len));
        }
    }
    let mut precise_pages = 0usize;
    let mut precise_bytes_kept = 0usize;
    let mut fallback_pages = 0usize;
    // Diagnostic flag: ignore precise ranges and mirror every accessed 4 KiB page in full.
    let force_whole_page = settings.force_whole_page;
    // Also mirror pages reached indirectly through mirrored pointers (e.g. `EMPTY_GROUP`
    // pointed to by an empty hashbrown table's `ctrl`), iterating to fixpoint.
    let mut visited: std::collections::HashSet<usize> = accessed_pages.iter().copied().collect();
    let mut pending_targets: Vec<usize> = Vec::new();
    for native_page in accessed_pages {
        let native_page = *native_page;
        // Find which image this page belongs to.
        let Some(synth_page) = table.native_to_synth(native_page) else {
            skipped += 1;
            if settings.wasm_mirror_trace {
                eprintln!(
                    "[azul-web] mirror SKIP native_page=0x{:x} — not in any tracked image",
                    native_page,
                );
            }
            continue;
        };
        // Mirror only exact accessed byte windows when available (pointer-translated below).
        if let Some(ranges) = ranges_by_page
            .get(&native_page)
            .filter(|_| !force_whole_page)
        {
            // Build a bitmap of which bytes are needed within the page
            // (handles overlapping / adjacent ranges naturally).
            let mut needed = [false; PAGE_SIZE];
            for (addr, len) in ranges {
                let in_page_start = addr.saturating_sub(native_page).min(PAGE_SIZE);
                let in_page_end = (addr + len).saturating_sub(native_page).min(PAGE_SIZE);
                for b in in_page_start..in_page_end {
                    needed[b] = true;
                }
            }
            // Read the page (we'll subset below).
            let raw_page =
                unsafe { core::slice::from_raw_parts(native_page as *const u8, PAGE_SIZE) };
            // Collect run starts/ends from the bitmap with a merge
            // tolerance: ≤16 byte gaps between needed bytes stay in
            // the same segment (per-segment header is ~5 bytes).
            const MERGE_GAP: usize = 16;
            let mut i = 0;
            let mut total_in_page = 0usize;
            while i < PAGE_SIZE {
                if !needed[i] {
                    i += 1;
                    continue;
                }
                let start = i;
                let mut end = i + 1;
                while end < PAGE_SIZE {
                    if needed[end] {
                        end += 1;
                        continue;
                    }
                    // Peek-ahead: if there's a needed byte within MERGE_GAP, keep going.
                    let mut peek = end;
                    let mut peek_found = false;
                    while peek < PAGE_SIZE && peek - end < MERGE_GAP {
                        if needed[peek] {
                            peek_found = true;
                            break;
                        }
                        peek += 1;
                    }
                    if peek_found {
                        end = peek + 1;
                    } else {
                        break;
                    }
                }
                // Capture this run's bytes + apply pointer translation.
                let mut run = raw_page[start..end].to_vec();
                let mut translated_in_run = 0usize;
                let run_off_in_page = start;
                // Align pointer scans to 8-byte page-relative boundaries (pages are 4 KiB-aligned
                // in synth space, so starting at the first aligned offset within the run ensures
                // every aligned pointer such as `EMPTY_GROUP` refs is translated).
                let align_skip = (8 - (run_off_in_page % 8)) % 8;
                for chunk_start in (align_skip..run.len()).step_by(8) {
                    if chunk_start + 8 > run.len() {
                        break;
                    }
                    let value = u64::from_le_bytes([
                        run[chunk_start],
                        run[chunk_start + 1],
                        run[chunk_start + 2],
                        run[chunk_start + 3],
                        run[chunk_start + 4],
                        run[chunk_start + 5],
                        run[chunk_start + 6],
                        run[chunk_start + 7],
                    ]);
                    // TLV thunk slot → magic PC (see AZ_TLV_MAGIC_PC).
                    if table.is_tlv_thunk_slot(native_page + run_off_in_page + chunk_start) {
                        run[chunk_start..chunk_start + 8]
                            .copy_from_slice(&AZ_TLV_MAGIC_PC.to_le_bytes());
                        translated_in_run += 1;
                        continue;
                    }
                    if let Some(synth) = table.native_to_synth(value as usize) {
                        let synth_bytes = (synth as u64).to_le_bytes();
                        run[chunk_start..chunk_start + 8].copy_from_slice(&synth_bytes);
                        translated_in_run += 1;
                        pending_targets.push(value as usize & !0xFFF);
                    } else if settings.trace_stale_ptr
                        && value >= 0x1_0000_0000
                        && value < 0x2_0000_0000_0000
                    {
                        // Log pointer-like values outside tracked images (baked-in heap/stack
                        // pointers that would deref OOB at runtime).
                        eprintln!(
                            "[azul-web] STALE-PTR(precise): synth=0x{:x} native=0x{:x} \
                             value=0x{:x}",
                            synth_page + start + chunk_start,
                            native_page + start + chunk_start,
                            value,
                        );
                    }
                }
                translated_total += translated_in_run;
                total_in_page += run.len();
                out.push(((synth_page + start) as u32, run));
                i = end;
            }
            precise_pages += 1;
            precise_bytes_kept += total_in_page;
            continue;
        }
        // No precise ranges for this page -- fall back to whole-page mirroring.
        fallback_pages += 1;
        if settings.wasm_mirror_trace {
            eprintln!(
                "[azul-web] mirror native_page=0x{:x} → synth=0x{:x} (whole-page fallback)",
                native_page, synth_page,
            );
        }
        // SAFETY: pages reachable from `adrp` targets in lifted code
        // are in mapped image segments — the loader put them there
        // and they stay mapped for the process lifetime. Reading
        // 4 KiB is safe; reads past the segment end are zero-filled
        // by the loader.
        let mut bytes =
            unsafe { core::slice::from_raw_parts(native_page as *const u8, PAGE_SIZE).to_vec() };
        // Translate 8-byte-aligned native image pointers in mirrored pages (e.g. `__DATA_CONST.__got`)
        // into synth addresses so dereferences stay within wasm linear memory.
        let mut translated_in_page = 0usize;
        for chunk_start in (0..PAGE_SIZE).step_by(8) {
            if chunk_start + 8 > PAGE_SIZE {
                break;
            }
            let value = u64::from_le_bytes([
                bytes[chunk_start],
                bytes[chunk_start + 1],
                bytes[chunk_start + 2],
                bytes[chunk_start + 3],
                bytes[chunk_start + 4],
                bytes[chunk_start + 5],
                bytes[chunk_start + 6],
                bytes[chunk_start + 7],
            ]);
            // TLV thunk slot → magic PC (see AZ_TLV_MAGIC_PC).
            if table.is_tlv_thunk_slot(native_page + chunk_start) {
                bytes[chunk_start..chunk_start + 8].copy_from_slice(&AZ_TLV_MAGIC_PC.to_le_bytes());
                translated_in_page += 1;
                continue;
            }
            if let Some(synth) = table.native_to_synth(value as usize) {
                let synth_bytes = (synth as u64).to_le_bytes();
                bytes[chunk_start..chunk_start + 8].copy_from_slice(&synth_bytes);
                translated_in_page += 1;
                pending_targets.push(value as usize & !0xFFF);
            } else if settings.trace_stale_ptr
                && value >= 0x1_0000_0000
                && value < 0x2_0000_0000_0000
            {
                eprintln!(
                    "[azul-web] STALE-PTR(page): synth=0x{:x} native=0x{:x} value=0x{:x}",
                    synth_page + chunk_start,
                    native_page + chunk_start,
                    value,
                );
            }
        }
        translated_total += translated_in_page;
        out.push((synth_page as u32, bytes));
    }
    // Transitively mirror pages targeted by rebased pointers up to a bounded fixpoint.
    let mut transitive_pages = 0usize;
    let mut budget = 20_000usize;
    while let Some(tp) = pending_targets.pop() {
        if budget == 0 {
            break;
        }
        if !visited.insert(tp) {
            continue;
        }
        let Some(synth_tp) = table.native_to_synth(tp) else {
            continue;
        };
        budget -= 1;
        // SAFETY: `tp` is in a tracked image's mapped range (native_to_synth
        // returned Some) → reading its 4 KiB page is safe.
        let mut bytes = unsafe { core::slice::from_raw_parts(tp as *const u8, PAGE_SIZE).to_vec() };
        for cs in (0..PAGE_SIZE).step_by(8) {
            let v = u64::from_le_bytes(bytes[cs..cs + 8].try_into().unwrap());
            // TLV thunk slot → magic PC (see AZ_TLV_MAGIC_PC).
            if table.is_tlv_thunk_slot(tp + cs) {
                bytes[cs..cs + 8].copy_from_slice(&AZ_TLV_MAGIC_PC.to_le_bytes());
                continue;
            }
            if let Some(synth) = table.native_to_synth(v as usize) {
                bytes[cs..cs + 8].copy_from_slice(&(synth as u64).to_le_bytes());
                pending_targets.push(v as usize & !0xFFF);
            }
        }
        out.push((synth_tp as u32, bytes));
        transitive_pages += 1;
    }
    if transitive_pages > 0 {
        eprintln!(
            "[azul-web] M12.7: transitively mirrored {} pointer-target pages",
            transitive_pages,
        );
    }
    out.sort_by_key(|(off, _)| *off);
    if translated_total > 0 {
        eprintln!(
            "[azul-web] M9-after-review v3: pointer-translated {} native→synth values in mirrored \
             pages",
            translated_total,
        );
    }
    if precise_pages > 0 || fallback_pages > 0 {
        eprintln!(
            "[azul-web] M10-E1 mirror: {} precise pages ({} bytes kept), {} whole-page fallbacks",
            precise_pages, precise_bytes_kept, fallback_pages,
        );
    }
    // Zero-trim mirrored pages into non-zero runs (30-80% smaller), merging zero gaps shorter
    // than `MIN_GAP` to avoid ~5-byte per-segment LEB128 header overhead.
    const MIN_GAP: usize = 16;
    let pre_trim_bytes: usize = out.iter().map(|(_, b)| b.len()).sum();
    let trimmed: Vec<(u32, Vec<u8>)> = out
        .into_iter()
        .flat_map(|(base, bytes)| split_nonzero_runs(base, bytes, MIN_GAP))
        .collect();
    let post_trim_bytes: usize = trimmed.iter().map(|(_, b)| b.len()).sum();
    let saved = pre_trim_bytes.saturating_sub(post_trim_bytes);
    if saved > 0 {
        eprintln!(
            "[azul-web] M10-E1 zero-trim: data bytes {} → {} ({} segments, saved {} bytes)",
            pre_trim_bytes,
            post_trim_bytes,
            trimmed.len(),
            saved,
        );
    }
    let out = trimmed;
    if skipped > 0 && settings.wasm_mirror_trace {
        eprintln!(
            "[azul-web] mirror: skipped {} accessed pages (not in any tracked image)",
            skipped,
        );
    }
    out
}

/// Split a mirrored page into non-zero runs emitted as data segments at `base + run_offset`.
/// Zero gaps shorter than `min_gap` stay merged to avoid ~5B segment-header overhead;
/// leading and trailing zeros are trimmed.
fn split_nonzero_runs(base: u32, bytes: Vec<u8>, min_gap: usize) -> Vec<(u32, Vec<u8>)> {
    let mut runs: Vec<(u32, Vec<u8>)> = Vec::new();
    let n = bytes.len();
    let mut i = 0usize;
    while i < n {
        // Skip leading zeros.
        while i < n && bytes[i] == 0 {
            i += 1;
        }
        if i >= n {
            break;
        }
        // Start of a non-zero run. Extend until we hit a zero-gap
        // ≥ min_gap or end of buffer.
        let run_start = i;
        let mut run_end = i;
        while run_end < n {
            // Advance run_end through nonzero bytes.
            while run_end < n && bytes[run_end] != 0 {
                run_end += 1;
            }
            // Peek the gap: count consecutive zeros from run_end.
            let mut gap = run_end;
            while gap < n && bytes[gap] == 0 {
                gap += 1;
            }
            let gap_len = gap - run_end;
            if gap_len >= min_gap || gap == n {
                // Long enough gap (or end of buffer): close this run.
                break;
            }
            // Merge the gap into the current run.
            run_end = gap;
        }
        let run_offset = run_start as u32;
        let run_bytes = bytes[run_start..run_end].to_vec();
        runs.push((base + run_offset, run_bytes));
        i = run_end;
    }
    // Emit a 1-byte zero segment for all-zero pages only when explicitly requested.
    runs
}

/// Legacy whole-section data mirror (unused; replaced by per-page mirroring).
#[allow(dead_code)]
#[cfg(feature = "web-transpiler")]
fn collect_synth_data_segments_legacy(
    table: &super::symbol_table::SymbolTable,
) -> Vec<(u32, Vec<u8>)> {
    let mut out: Vec<(u32, Vec<u8>)> = Vec::new();
    // Per-section size cap (skip pathologically large sections;
    // mini.wasm bloat scales linearly with mirrored bytes).
    const PER_SECTION_LIMIT: usize = 32 * 1024 * 1024;
    // Upper bound below the bump-heap base (160 MiB; keep in sync with `loader_js.rs`).
    const SYNTH_OFFSET_LIMIT: u64 = 160 * 1024 * 1024;
    for rebase in table.image_rebases() {
        // Re-derive each image's data sections by re-parsing its
        // bytes. The on-disk Vec<u8> stays alive in SymbolTable's
        // `image_bytes` for this purpose.
        let path = std::path::Path::new(&rebase.path);
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let parsed = match goblin::Object::parse(&bytes) {
            Ok(p) => p,
            Err(_) => continue,
        };
        // Reuse helper section enumeration while applying the synth-offset bounds check below.
        let sections: Vec<(u64, u64)> = match parsed {
            goblin::Object::Mach(goblin::mach::Mach::Binary(macho)) => {
                super::symbol_table::collect_macho_low32_sections(
                    &macho,
                    &bytes,
                    /* slide= */ 0,
                    u32::MAX,
                )
            }
            goblin::Object::Mach(goblin::mach::Mach::Fat(fat)) => {
                match super::symbol_table::pick_fat_slice(&fat, &bytes) {
                    Ok(Some(macho)) => super::symbol_table::collect_macho_low32_sections(
                        &macho,
                        &bytes,
                        0,
                        u32::MAX,
                    ),
                    _ => Vec::new(),
                }
            }
            goblin::Object::Elf(elf) => {
                super::symbol_table::collect_elf_low32_sections(&elf, &bytes, 0, u32::MAX)
            }
            _ => Vec::new(),
        };
        // Map `section_addr` (`file_vmaddr`) to synth offset:
        // `synth_offset = rebase.synth_base + (file_vmaddr - file_native_min)`
        // where `rebase.native_base = file_native_min + slide`.
        for (section_file_vmaddr, section_size) in sections {
            if section_size == 0 || section_size as usize > PER_SECTION_LIMIT {
                continue;
            }
            // `file_native_min` is not stored directly on the rebase; infer Mach-O exec
            // (`0x100000000` PAGEZERO base) vs dylib (`0`) heuristically to derive the offset.
            let file_offset_within_image = if section_file_vmaddr >= 0x1_0000_0000 {
                // Mach-O exec: __TEXT starts at 0x100000000
                section_file_vmaddr - 0x1_0000_0000
            } else {
                section_file_vmaddr
            };
            let synth_offset = (rebase.synth_base as u64).wrapping_add(file_offset_within_image);
            if synth_offset == 0 || synth_offset + section_size > SYNTH_OFFSET_LIMIT {
                continue;
            }
            // The bytes live at `native_base + file_offset_within_image`
            // (= file_vmaddr + slide once slide-correction is folded in).
            // Equivalently: rebase.native_base + file_offset_within_image.
            let live_addr = rebase
                .native_base
                .wrapping_add(file_offset_within_image as usize);
            let mirrored = unsafe {
                core::slice::from_raw_parts(live_addr as *const u8, section_size as usize).to_vec()
            };
            out.push((synth_offset as u32, mirrored));
        }
    }
    out.sort_by_key(|(off, _)| *off);
    out.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    out
}

/// Append the given `(wasm_offset, bytes)` pairs as new active Data
/// segments to `wasm`'s Data section. Creates a Data section if one
/// doesn't exist. Also updates the `DataCount` section (id 12) when
/// present (used by reference-typed wasm modules).
fn patch_wasm_add_data_segments(
    wasm: &mut Vec<u8>,
    segments: &[(u32, Vec<u8>)],
) -> Result<usize, String> {
    if segments.is_empty() {
        return Ok(0);
    }
    if wasm.len() < 8 || &wasm[..8] != b"\x00asm\x01\x00\x00\x00" {
        return Err("not a wasm module".into());
    }

    // Encode each new segment: [mem_kind=0x00, offset_expr, data_size, data_bytes]
    // offset_expr = i32.const N end = 0x41 <sleb128> 0x0B.
    fn encode_segment(offset: u32, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + data.len());
        out.push(0x00); // mem_kind: active, memidx=0 implicit
        out.push(0x41); // i32.const
        out.extend(encode_sleb128(offset as i64));
        out.push(0x0B); // end
        out.extend(encode_uleb128(data.len() as u64));
        out.extend_from_slice(data);
        out
    }
    let new_segment_blobs: Vec<Vec<u8>> = segments
        .iter()
        .map(|(off, data)| encode_segment(*off, data))
        .collect();
    let added_count = new_segment_blobs.len();
    let new_segments_concat: Vec<u8> = new_segment_blobs.into_iter().flatten().collect();

    // Scan for Data section (id 11). If found, append; if not, create.
    let mut i = 8;
    let mut data_section: Option<(usize, usize, usize)> = None; // (size_offset, payload_start,
                                                                // payload_end)
    let mut data_count_section_size_offset: Option<usize> = None;
    let mut insert_pos: usize = wasm.len(); // for new Data section if none exists

    while i < wasm.len() {
        let section_id = wasm[i];
        i += 1;
        let (section_size, leb_bytes) =
            decode_uleb128(&wasm[i..]).ok_or_else(|| "bad section-size uleb128".to_string())?;
        let size_offset = i;
        i += leb_bytes;
        let payload_start = i;
        let payload_end = i + section_size as usize;
        if payload_end > wasm.len() {
            return Err(format!("section {} overruns wasm", section_id));
        }
        if section_id == 11 {
            data_section = Some((size_offset, payload_start, payload_end));
        }
        if section_id == 12 {
            data_count_section_size_offset = Some(size_offset);
        }
        // Insert a new Data section after section 10 (Code) if none exists yet.
        if section_id == 10 {
            insert_pos = payload_end;
        }
        i = payload_end;
    }

    if let Some((size_offset, payload_start, payload_end)) = data_section {
        // Modify existing Data section: increment count, append segments.
        let (count, count_lb) = decode_uleb128(&wasm[payload_start..payload_end])
            .ok_or_else(|| "bad Data count uleb128".to_string())?;
        let new_count = count + added_count as u64;
        let new_count_bytes = encode_uleb128(new_count);

        let old_count_len = count_lb;
        let count_delta = new_count_bytes.len() as i64 - old_count_len as i64;

        // Update section size: old + (count_delta + new_segments_size)
        let new_section_size =
            (payload_end - payload_start) as i64 + count_delta + new_segments_concat.len() as i64;
        if new_section_size < 0 {
            return Err("negative section size".into());
        }
        let new_size_bytes = encode_uleb128(new_section_size as u64);

        // Splice in the new bytes. Order matters since we're modifying
        // ranges in the original buffer.
        // 1. Replace count uleb128.
        wasm.splice(payload_start..payload_start + count_lb, new_count_bytes);
        // The new payload_end shifts by count_delta. The append position
        // is at the (shifted) old payload_end.
        let new_payload_end_pos = (payload_end as i64 + count_delta) as usize;
        wasm.splice(
            new_payload_end_pos..new_payload_end_pos,
            new_segments_concat,
        );
        // 2. Update section size ULEB128 at `size_offset` (prior to the appended bytes).
        let old_size_len = leb_count_at(wasm, size_offset);
        wasm.splice(size_offset..size_offset + old_size_len, new_size_bytes);
    } else {
        // Create a new Data section.
        let mut payload: Vec<u8> = Vec::new();
        payload.extend(encode_uleb128(added_count as u64));
        payload.extend(new_segments_concat);

        let mut new_section: Vec<u8> = Vec::new();
        new_section.push(11);
        new_section.extend(encode_uleb128(payload.len() as u64));
        new_section.extend(payload);

        wasm.splice(insert_pos..insert_pos, new_section);
    }

    // Update DataCount section (id 12) if present — its single uleb
    // payload must equal the number of data segments.
    if let Some(size_offset) = data_count_section_size_offset {
        // Re-locate after our modifications: rescan for section 12.
        let mut i = 8;
        let mut found_dc: Option<(usize, usize, usize)> = None;
        while i < wasm.len() {
            let section_id = wasm[i];
            i += 1;
            let (section_size, leb_bytes) = decode_uleb128(&wasm[i..])
                .ok_or_else(|| "rescan: bad section-size uleb128".to_string())?;
            let new_size_offset = i;
            i += leb_bytes;
            let payload_start = i;
            let payload_end = i + section_size as usize;
            if section_id == 12 {
                found_dc = Some((new_size_offset, payload_start, payload_end));
                break;
            }
            i = payload_end;
        }
        let _ = size_offset;
        if let Some((dc_size_offset, payload_start, payload_end)) = found_dc {
            let (old_count, _) = decode_uleb128(&wasm[payload_start..payload_end])
                .ok_or_else(|| "bad DataCount uleb128".to_string())?;
            let new_count = old_count + added_count as u64;
            let new_count_bytes = encode_uleb128(new_count);
            let new_payload_len = new_count_bytes.len();
            let new_section_size_bytes = encode_uleb128(new_payload_len as u64);
            let old_size_len = leb_count_at(wasm, dc_size_offset);
            // Replace section payload + size.
            wasm.splice(payload_start..payload_end, new_count_bytes);
            wasm.splice(
                dc_size_offset..dc_size_offset + old_size_len,
                new_section_size_bytes,
            );
        }
    }

    Ok(added_count)
}

/// Count the number of bytes in the ULEB128 starting at `wasm[pos]`.
fn leb_count_at(wasm: &[u8], pos: usize) -> usize {
    let mut n = 0;
    for &b in &wasm[pos..] {
        n += 1;
        if (b & 0x80) == 0 {
            break;
        }
    }
    n
}

/// Replace global[0]'s init expression with `i32.const new_sp; end`.
/// Returns the previous SP value on success. Assumes global[0] is the
/// stack pointer (the wasm-ld convention).
fn patch_wasm_sp_init(wasm: &mut Vec<u8>, new_sp: u32) -> Result<i64, String> {
    if wasm.len() < 8 || &wasm[..8] != b"\x00asm\x01\x00\x00\x00" {
        return Err("not a wasm module".into());
    }
    let mut i = 8;
    while i < wasm.len() {
        let section_id = wasm[i];
        i += 1;
        let (section_size, leb_bytes) =
            decode_uleb128(&wasm[i..]).ok_or_else(|| "bad section-size uleb128".to_string())?;
        let size_offset = i; // byte offset of section size's first byte
        i += leb_bytes;
        let payload_start = i;
        let payload_end = i + section_size as usize;
        if payload_end > wasm.len() {
            return Err(format!("section {} overruns wasm", section_id));
        }
        if section_id != 6 {
            // not Global; skip
            i = payload_end;
            continue;
        }
        // Global section payload: [count uleb, [global_type, init_expr]+]
        let (count, count_lb) = decode_uleb128(&wasm[payload_start..payload_end])
            .ok_or_else(|| "bad global count uleb128".to_string())?;
        if count == 0 {
            return Err("no globals".into());
        }
        let mut p = payload_start + count_lb;
        // global[0] type: 1 byte value_type (i32 = 0x7F), 1 byte mut flag.
        if wasm[p] != 0x7F {
            return Err(format!("global[0] is not i32 (type = 0x{:02x})", wasm[p]));
        }
        p += 2; // skip value_type + mut
                // init_expr starts with an opcode.
        if wasm[p] != 0x41 {
            return Err(format!(
                "global[0] init not i32.const (opcode = 0x{:02x})",
                wasm[p]
            ));
        }
        let init_start = p;
        p += 1;
        // Decode the existing sleb128 value (for logging) and skip to end-marker.
        let (old_value, val_bytes) =
            decode_sleb128(&wasm[p..]).ok_or_else(|| "bad init sleb128".to_string())?;
        p += val_bytes;
        if wasm[p] != 0x0B {
            return Err(format!(
                "expected init end marker (0x0B), got 0x{:02x}",
                wasm[p]
            ));
        }
        let init_end = p + 1; // exclusive

        // Build the replacement bytes: i32.const NEW_SP, end.
        let mut new_init: Vec<u8> = vec![0x41];
        new_init.extend(encode_sleb128(new_sp as i64));
        new_init.push(0x0B);

        let old_init_len = init_end - init_start;
        let new_init_len = new_init.len();
        let size_delta = new_init_len as i64 - old_init_len as i64;

        // Splice the init expression.
        wasm.splice(init_start..init_end, new_init);

        // Update the section size uleb128. New section size = old + delta.
        let new_section_size = (section_size as i64) + size_delta;
        if new_section_size < 0 {
            return Err("negative section size after patch".into());
        }
        let new_size_bytes = encode_uleb128(new_section_size as u64);
        wasm.splice(size_offset..size_offset + leb_bytes, new_size_bytes);

        return Ok(old_value);
    }
    Err("no Global section found".into())
}

/// Decode an unsigned LEB128 from the start of `bytes`. Returns
/// `(value, n_bytes_consumed)` or `None` on overflow / truncation.
fn decode_uleb128(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value: u64 = 0;
    let mut shift: u32 = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if shift >= 64 {
            return None;
        }
        value |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some((value, i + 1));
        }
        shift += 7;
    }
    None
}

/// Decode a signed LEB128 from the start of `bytes`. Returns
/// `(value, n_bytes_consumed)` or `None` on overflow / truncation.
fn decode_sleb128(bytes: &[u8]) -> Option<(i64, usize)> {
    let mut value: i64 = 0;
    let mut shift: u32 = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if shift >= 64 {
            return None;
        }
        value |= ((b & 0x7F) as i64) << shift;
        shift += 7;
        if (b & 0x80) == 0 {
            // Sign-extend if the value bit at position `shift-1` is set.
            if shift < 64 && (b & 0x40) != 0 {
                value |= -1i64 << shift;
            }
            return Some((value, i + 1));
        }
    }
    None
}

/// Encode `value` as unsigned LEB128.
fn encode_uleb128(mut value: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(5);
    loop {
        let mut byte = (value & 0x7F) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            return out;
        }
    }
}

/// Encode `value` as signed LEB128.
fn encode_sleb128(mut value: i64) -> Vec<u8> {
    let mut out = Vec::with_capacity(5);
    loop {
        let byte = (value & 0x7F) as u8;
        let sign_bit_set = (byte & 0x40) != 0;
        // Arithmetic right-shift by 7.
        value >>= 7;
        let done = (value == 0 && !sign_bit_set) || (value == -1 && sign_bit_set);
        let with_continuation = if done { byte } else { byte | 0x80 };
        out.push(with_continuation);
        if done {
            return out;
        }
    }
}

/// Memory-import vs own-memory mode for [`RemillTranspiler::link_objects_to_wasm`].
/// Mini exports linear `memory`; callback/layout modules import `env.memory` to share it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryMode {
    /// `--initial-memory=N` -- export an owned `memory` (used by the mini wasm).
    OwnMemory,
    /// `--import-memory` -- import `env.memory` supplied by JS from mini at instantiation.
    ImportMemory,
}

/// Output of [`RemillTranspiler::lift_boundary_to_wasm`] for one `api.json::Framework` symbol.
/// Exports `sub_<canonical_hex>` so dependent modules can call it via `env.sub_<canonical_hex>`.
#[derive(Debug, Clone)]
pub struct BoundaryShard {
    /// Canonical (post-PLT-chase) address of the boundary symbol
    /// in the loaded image. Used as the dedup key when the
    /// orchestrator unions used-boundary sets across many lifts.
    pub canonical_addr: usize,
    /// Canonical C-API name (`AzRefAny_clone`, `AzDom_addChild`, ...).
    pub canonical_name: String,
    /// Exported wasm symbol (`sub_<canonical_synth_hex>`), wired to `env.sub_<canonical_synth_hex>`
    /// on dependent modules.
    pub body_export: String,
    /// Internal wrapper export name (`AzBoundary_<synth_hex>`) for diagnostics; not called directly.
    pub wrapper_export: String,
    /// FNV-1a 64-bit content hash of the wasm bytes. Used in the
    /// served URL `/az/fn/<canonical_name>.<content_hash>.wasm` for
    /// browser cache busting.
    pub content_hash: String,
    /// The shard's wasm bytes (the contents of the served wasm file).
    pub wasm_bytes: Vec<u8>,
    /// Canonical addresses of other boundary symbols reached by BFS so downstream shards lift too.
    pub transitive_boundaries: Vec<usize>,
}

/// Neutralize recursive `bl` instructions inside `bytes` before remill's `TraceLifter` runs.
///
/// Without this, `TraceLifter` re-enters internal `bl` targets without resetting per-trace state,
/// causing unbounded module growth (15+ GiB). Rewriting any `bl <imm26>` whose target lies within
/// `[0, bytes.len())` by `+0x1000000` words (16 MiB) sends it outside the buffer so remill emits
/// `__remill_function_call(missing_block)`, which the boundary/forwarder stub resolves at link time.
#[cfg(all(feature = "web-transpiler", target_arch = "aarch64"))]
#[cfg(target_arch = "aarch64")]
fn rewrite_recursive_bl(bytes: &mut [u8]) {
    if bytes.len() < 4 {
        return;
    }
    let buf_len = bytes.len() as i64;
    let chunk_count = bytes.len() / 4;
    for i in 0..chunk_count {
        let off = i * 4;
        let insn = u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
        // bl: bits 31:26 = 100101 (0x25). High byte starts with
        // 0x94 (imm26 sign bit = 0, positive) or 0x97 (sign bit = 1, negative).
        // Mask 0xFC000000 isolates the opcode.
        if (insn & 0xFC00_0000) != 0x9400_0000 {
            continue;
        }
        // Sign-extend imm26 (bits 25:0) to i32.
        let mut imm26 = (insn & 0x03FF_FFFF) as i32;
        if imm26 & 0x0200_0000 != 0 {
            imm26 |= 0xFC00_0000_u32 as i32; // sign-extend
        }
        let byte_offset = (imm26 as i64) << 2;
        let target = (off as i64) + byte_offset;
        // Only rewrite if target lands inside the buffer.
        if target < 0 || target >= buf_len {
            continue;
        }
        // Rewrite to a bl with imm26 = +0x1000000 (16 MiB forward).
        // New offset = 0x4000000 bytes (within imm26 range since
        // imm26 max = 2^25-1 = 0x1FFFFFF and we use 0x1000000).
        let new_insn = 0x9400_0000 | 0x0100_0000_u32;
        let le = new_insn.to_le_bytes();
        bytes[off] = le[0];
        bytes[off + 1] = le[1];
        bytes[off + 2] = le[2];
        bytes[off + 3] = le[3];
    }
}

/// Rewrite ARMv8.3 `LDAPR`/`LDAPRB`/`LDAPRH` to pre-ARMv8.3 `LDAR`/`LDARB`/`LDARH` so
/// remill's decoder lifts them (equivalent under single-threaded wasm execution).
///
/// Masked with `0xFFFFFC00` (keeping `Rn`/`Rt`):
/// - `LDAPR*`: `0x38BFC000` (8b), `0x78BFC000` (16b), `0xB8BFC000` (32b), `0xF8BFC000` (64b)
/// - `LDAR*`:  `0x08DFFC00` (8b), `0x48DFFC00` (16b), `0x88DFFC00` (32b), `0xC8DFFC00` (64b)
#[cfg(all(feature = "web-transpiler", target_arch = "aarch64"))]
#[cfg(target_arch = "aarch64")]
fn rewrite_ldapr_to_ldar(bytes: &mut [u8]) {
    // AArch64 instructions are 4-byte aligned (little-endian on Apple).
    if bytes.len() < 4 {
        return;
    }
    let chunk_count = bytes.len() / 4;
    for i in 0..chunk_count {
        let off = i * 4;
        let insn = u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
        // LDAPR* form: bits 23..21 = 101, bits 15..10 = 110000.
        // Top byte / size: B=0x38, H=0x78, W=0xB8, X=0xF8.
        // LDAR* form:     bits 23..21 = 110, bits 15..10 = 111111.
        // Mask isolates: 0xFFFF_FC00 covers the opcode bits.
        let masked = insn & 0xFFFF_FC00;
        let new = match masked {
            0x38BF_C000 => Some(0x08DF_FC00), // LDAPRB → LDARB
            0x78BF_C000 => Some(0x48DF_FC00), // LDAPRH → LDARH
            0xB8BF_C000 => Some(0x88DF_FC00), // LDAPR_32 → LDAR_32
            0xF8BF_C000 => Some(0xC8DF_FC00), // LDAPR_64 → LDAR_64
            _ => None,
        };
        if let Some(new_top) = new {
            let rewritten = new_top | (insn & 0x0000_03FF);
            let le = rewritten.to_le_bytes();
            bytes[off] = le[0];
            bytes[off + 1] = le[1];
            bytes[off + 2] = le[2];
            bytes[off + 3] = le[3];
        }
    }
}

// x86-64 byte scanners (Windows port)
//
// Variable-length x86 instructions (1-15 bytes) are decoded via `iced-x86` seeded with
// synthetic `fn_addr`, keeping returned targets in lift space like the arm64 scanners.
#[cfg(all(feature = "web-transpiler", target_arch = "x86_64"))]
mod x86_scan {
    use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind};

    fn decode_all(fn_bytes: &[u8], fn_addr: usize) -> Vec<Instruction> {
        let mut dec = Decoder::with_ip(64, fn_bytes, fn_addr as u64, DecoderOptions::NONE);
        let mut out = Vec::new();
        let mut insn = Instruction::default();
        while dec.can_decode() {
            dec.decode_out(&mut insn);
            out.push(insn);
        }
        out
    }

    /// 4-KiB page targets of RIP-relative operands (x86 sibling of `scan_arm64_adrp_pages`).
    pub fn riprel_pages(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
        let mut pages: Vec<usize> = decode_all(fn_bytes, fn_addr)
            .iter()
            .filter(|i| i.is_ip_rel_memory_operand())
            .map(|i| (i.ip_rel_memory_address() as usize) & !0xFFF)
            .collect();
        pages.sort_unstable();
        pages.dedup();
        pages
    }

    /// Exact `(addr, len)` data accesses through RIP-relative operands (x86 sibling of
    /// `scan_arm64_adrp_accesses`). `lea` (size 0) records 8 bytes to cover the first quadword.
    pub fn riprel_accesses(fn_bytes: &[u8], fn_addr: usize) -> Vec<(usize, usize)> {
        decode_all(fn_bytes, fn_addr)
            .iter()
            .filter(|i| i.is_ip_rel_memory_operand())
            .map(|i| {
                let sz = i.memory_size().size();
                if i.mnemonic() == Mnemonic::Lea {
                    // `lea` has `memory_size() == 0` but materializes base addresses of vtables,
                    // structs, and jump tables indexed by later instructions; mirror `LEA_MIRROR_WINDOW`.
                    return (i.ip_rel_memory_address() as usize, LEA_MIRROR_WINDOW);
                }
                (
                    i.ip_rel_memory_address() as usize,
                    if sz == 0 { 8 } else { sz },
                )
            })
            .collect()
    }

    /// Window (1024 B = 256 i32 jump-table entries) mirrored at `lea`-materialized bases for
    /// vtables, fn-ptr tables, const structs, and switch jump tables (both devirtualization and
    /// runtime data mirroring consume these ranges).
    const LEA_MIRROR_WINDOW: usize = 1024;

    /// Direct near `call rel32` / tail-`jmp rel32` targets (x86 sibling of `scan_arm64_bl_b_targets`).
    /// Calls always count; `jmp` only when targeting outside the function.
    pub fn call_jmp_targets(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
        let lo = fn_addr;
        let hi = fn_addr + fn_bytes.len();
        let mut out = Vec::new();
        for insn in decode_all(fn_bytes, fn_addr) {
            let near = matches!(
                insn.op0_kind(),
                OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
            );
            if !near {
                continue;
            }
            match insn.flow_control() {
                FlowControl::Call => out.push(insn.near_branch_target() as usize),
                FlowControl::UnconditionalBranch => {
                    let t = insn.near_branch_target() as usize;
                    if t < lo || t >= hi {
                        out.push(t);
                    }
                }
                _ => {}
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Cross-function tail-call targets (`jmp <rel>` into another function's entry).
    ///
    /// Returns all unconditional near-branch targets so the caller can filter via exact
    /// `SymbolTable::lookup` (avoiding range checks that swallow adjacent tiny thunks).
    pub fn tail_jmp_targets(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
        let mut out: Vec<usize> = decode_all(fn_bytes, fn_addr)
            .iter()
            .filter(|i| {
                i.flow_control() == FlowControl::UnconditionalBranch
                    && matches!(
                        i.op0_kind(),
                        OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
                    )
            })
            .map(|i| i.near_branch_target() as usize)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Code addresses materialized by `lea reg, [rip+disp]` (x86 sibling of
    /// `scan_arm64_adrp_add_code_targets`), filtered through `SymbolTable` by the caller.
    pub fn lea_code_targets(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
        let mut out: Vec<usize> = decode_all(fn_bytes, fn_addr)
            .iter()
            .filter(|i| i.mnemonic() == Mnemonic::Lea && i.is_ip_rel_memory_operand())
            .map(|i| i.ip_rel_memory_address() as usize)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Code pointers inside const data referenced via `lea reg, [rip+disp]` (e.g. vtables,
    /// `fmt::Arguments`). Scans a bounded window clamped to the owning loaded image for
    /// 8-byte-aligned values resolving to recursable `.text` functions.
    pub fn data_referenced_code_ptrs(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
        use crate::web::symbol_table::SymKind;
        let Some(table) = crate::web::symbol_table::get() else {
            return Vec::new();
        };
        let images = table.image_rebases();
        const WINDOW: usize = 512;
        let mut out = Vec::new();
        for insn in decode_all(fn_bytes, fn_addr) {
            if insn.mnemonic() != Mnemonic::Lea || !insn.is_ip_rel_memory_operand() {
                continue;
            }
            let d = insn.ip_rel_memory_address() as usize;
            // A lea whose target is itself a code fn is `lea_code_targets`' job.
            if table
                .resolve(d)
                .is_some_and(|e| matches!(e.kind, SymKind::Function))
            {
                continue;
            }
            // Only read data inside a loaded image (mapped for process lifetime), clamping to image end.
            let Some(img) = images
                .iter()
                .find(|r| d >= r.native_base && d < r.native_end)
            else {
                continue;
            };
            // 8-byte aligned start (vtables/fn-ptr arrays always are).
            if d % 8 != 0 {
                continue;
            }
            let end = d.saturating_add(WINDOW).min(img.native_end);
            if end < d + 8 {
                continue;
            }
            // SAFETY: [d, end) ⊂ [native_base, native_end) of a loaded image,
            // which the loader keeps mapped for the process lifetime.
            let data = unsafe { core::slice::from_raw_parts(d as *const u8, end - d) };
            // Scan 8-byte slots up to a consecutive non-pointer run threshold: Rust vtables and
            // enum tables interleave 2-4 non-fn slots (size, align, names) between fn pointers,
            // so stopping on the first non-pointer would drop methods.
            const MAX_SLOTS: usize = 64;
            const MAX_CONSECUTIVE_MISSES: usize = 6;
            let mut i = 0usize;
            let mut slots = 0usize;
            let mut misses = 0usize;
            while i + 8 <= data.len() && slots < MAX_SLOTS {
                let v = u64::from_le_bytes(data[i..i + 8].try_into().unwrap()) as usize;
                let is_fn = table.resolve(v).is_some_and(|e| {
                    matches!(e.kind, SymKind::Function) && e.classification.is_recursable()
                });
                if is_fn {
                    out.push(v);
                    misses = 0;
                } else {
                    misses += 1;
                    if misses >= MAX_CONSECUTIVE_MISSES {
                        break;
                    }
                }
                i += 8;
                slots += 1;
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Rewrite Windows IAT indirect calls/jumps (`FF 15 disp32` / `FF 25 disp32`) to direct
    /// `E8/E9 rel32` + `NOP` (`rel32 = synth(import) - synth(call) - 5`) so cross-image
    /// callees appear as `sub_<synth>` externs and get lifted.
    ///
    /// Untracked external imports (ucrt/kernel32) remain indirect for name/address interception.
    /// Reads bound IAT slots from live `fn_addr` and lifts at synthetic `lift_addr`.
    pub fn rewrite_iat_calls(bytes: &mut [u8], fn_addr: usize, lift_addr: u64) {
        let table = match crate::web::symbol_table::get() {
            Some(t) => t,
            None => return,
        };
        let mut patches: Vec<(usize, u8, i32)> = Vec::new();
        for insn in decode_all(bytes, fn_addr) {
            let is_call = insn.flow_control() == FlowControl::IndirectCall;
            let is_jmp = insn.flow_control() == FlowControl::IndirectBranch;
            if !(is_call || is_jmp) || !insn.is_ip_rel_memory_operand() || insn.len() != 6 {
                continue;
            }
            let slot = insn.ip_rel_memory_address() as usize;
            if slot < 0x1_0000 {
                continue;
            }
            // SAFETY: the IAT slot lives in the loaded image's .idata,
            // mapped + loader-bound for the process lifetime. Read-only.
            let target = unsafe { core::ptr::read_unaligned(slot as *const u64) } as usize;
            let Some(synth_target) = table.native_to_synth(target) else {
                continue; // system import (no synth) — leave indirect
            };
            let buf_off = (insn.ip() - fn_addr as u64) as usize;
            if buf_off + 6 > bytes.len() {
                continue;
            }
            let synth_call = lift_addr.wrapping_add(buf_off as u64);
            let rel = (synth_target as i64) - (synth_call as i64) - 5;
            if rel < i32::MIN as i64 || rel > i32::MAX as i64 {
                continue;
            }
            patches.push((buf_off, if is_call { 0xE8 } else { 0xE9 }, rel as i32));
        }
        for (off, opcode, rel) in patches {
            bytes[off] = opcode;
            bytes[off + 1..off + 5].copy_from_slice(&rel.to_le_bytes());
            bytes[off + 5] = 0x90; // NOP — pad the freed 6th byte
        }
    }

    /// Neutralize in-buffer `call rel32` (`E8`) targets (x86 sibling of `rewrite_recursive_bl`)
    /// by biasing targets within `[0, bytes.len())` by `+0x1000_0000` so remill uses the
    /// missing-block path and wasm linking resolves recursion by symbol name.
    pub fn rewrite_recursive_call(bytes: &mut [u8]) {
        let insns = decode_all(bytes, 0);
        let len = bytes.len() as u64;
        let mut patch_offs: Vec<usize> = Vec::new();
        for insn in &insns {
            if insn.flow_control() == FlowControl::Call
                && matches!(insn.op0_kind(), OpKind::NearBranch64)
            {
                let t = insn.near_branch_target();
                if t < len {
                    let ip_off = insn.ip() as usize;
                    if ip_off < bytes.len() && bytes[ip_off] == 0xE8 && insn.len() == 5 {
                        patch_offs.push(ip_off + 1);
                    }
                }
            }
        }
        for p in patch_offs {
            let new_rel: i32 = 0x1000_0000;
            bytes[p..p + 4].copy_from_slice(&new_rel.to_le_bytes());
        }
    }
}

// ── Arch-neutral scanner dispatch ───────────────────────────────────
// Call sites use these; the per-ISA implementations live above.

/// Pre-lift byte rewrites: aarch64 converts `LDAPR`->`LDAR` and escapes recursive `bl`;
/// x86-64 escapes recursive `call rel32` (TSO ordering needs no load rewrite).
#[cfg(feature = "web-transpiler")]
fn rewrite_guest_pre_lift(bytes: &mut [u8]) {
    #[cfg(target_arch = "aarch64")]
    {
        rewrite_ldapr_to_ldar(bytes);
        rewrite_recursive_bl(bytes);
    }
    #[cfg(target_arch = "x86_64")]
    x86_scan::rewrite_recursive_call(bytes);
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    let _ = bytes;
}

/// Page targets of PC-relative data addressing (adrp / RIP-relative).
#[cfg(feature = "web-transpiler")]
fn scan_guest_page_targets(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
    #[cfg(target_arch = "aarch64")]
    return scan_arm64_adrp_pages(fn_bytes, fn_addr);
    #[cfg(target_arch = "x86_64")]
    return x86_scan::riprel_pages(fn_bytes, fn_addr);
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        let _ = (fn_bytes, fn_addr);
        Vec::new()
    }
}

/// Exact (addr, len) PC-relative data accesses.
#[cfg(feature = "web-transpiler")]
fn scan_guest_data_accesses(fn_bytes: &[u8], fn_addr: usize) -> Vec<(usize, usize)> {
    #[cfg(target_arch = "aarch64")]
    return scan_arm64_adrp_accesses(fn_bytes, fn_addr);
    #[cfg(target_arch = "x86_64")]
    return x86_scan::riprel_accesses(fn_bytes, fn_addr);
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        let _ = (fn_bytes, fn_addr);
        Vec::new()
    }
}

/// Cross-function tail-call targets only (arm64 `b` / x86-64 `jmp`).
/// Kept separate from `scan_guest_branch_targets` because direct calls already surface
/// as `sub_<hex>` externs in lifted IR while tail jumps lower to `__remill_missing_block`.
#[cfg(feature = "web-transpiler")]
fn scan_guest_tail_call_targets(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
    #[cfg(target_arch = "aarch64")]
    {
        // imm26 (signed) * 4, PC-relative to the instruction itself.
        let mut out = Vec::new();
        let mut off = 0usize;
        while off + 4 <= fn_bytes.len() {
            let instr = u32::from_le_bytes([
                fn_bytes[off],
                fn_bytes[off + 1],
                fn_bytes[off + 2],
                fn_bytes[off + 3],
            ]);
            if (instr >> 26) == 0x5 {
                let simm = (((instr & 0x03FF_FFFF) as i64) << 38) >> 38;
                out.push((fn_addr.wrapping_add(off) as i64).wrapping_add(simm * 4) as usize);
            }
            off += 4;
        }
        out.sort_unstable();
        out.dedup();
        return out;
    }
    #[cfg(target_arch = "x86_64")]
    return x86_scan::tail_jmp_targets(fn_bytes, fn_addr);
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        let _ = (fn_bytes, fn_addr);
        Vec::new()
    }
}

/// Direct call and tail-jump targets (`bl`/`b` on arm64, `call`/`jmp rel32` on x86-64).
#[cfg(feature = "web-transpiler")]
fn scan_guest_branch_targets(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
    #[cfg(target_arch = "aarch64")]
    return scan_arm64_bl_b_targets(fn_bytes, fn_addr);
    #[cfg(target_arch = "x86_64")]
    return x86_scan::call_jmp_targets(fn_bytes, fn_addr);
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        let _ = (fn_bytes, fn_addr);
        Vec::new()
    }
}

/// PC-relative code-address materializations (`adrp+add` on arm64, RIP-relative `lea` on x86-64).
#[cfg(feature = "web-transpiler")]
fn scan_guest_code_addr_targets(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
    #[cfg(target_arch = "aarch64")]
    return scan_arm64_adrp_add_code_targets(fn_bytes, fn_addr);
    #[cfg(target_arch = "x86_64")]
    return x86_scan::lea_code_targets(fn_bytes, fn_addr);
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        let _ = (fn_bytes, fn_addr);
        Vec::new()
    }
}

/// Code pointers inside const data referenced by a function (vtables, trait objects,
/// `fmt::Arguments`); currently implemented on x86-64 only.
fn scan_guest_data_code_ptrs(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
    #[cfg(target_arch = "x86_64")]
    return x86_scan::data_referenced_code_ptrs(fn_bytes, fn_addr);
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (fn_bytes, fn_addr);
        Vec::new()
    }
}

/// Per-call options for [`RemillTranspiler::lift_with_transitive_deps_ex`].
#[derive(Debug, Clone)]
pub struct LiftOpts {
    /// Pre-linked object files to add to the wasm-ld input set
    /// alongside the lifted .o's. Used to bundle hand-written
    /// helpers (e.g. `bump_helpers.o`) into the final wasm.
    pub extra_objects: Vec<PathBuf>,
    /// Extra export names to pass to wasm-ld's `--export=` list.
    /// Used for symbols defined in `extra_objects` that wouldn't
    /// otherwise survive `--gc-sections`.
    pub extra_exports_passthrough: Vec<String>,
    /// Whether the produced wasm owns its memory (mini.wasm) or
    /// imports `env.memory` from another wasm (per-cb / per-layout).
    pub memory_mode: MemoryMode,
    /// Maximum functions pulled into the transitive closure (`DEFAULT_CB_MAX_DEPTH` by default;
    /// raised for eventloop cascade and layout lifts).
    pub max_recursive_depth: usize,
    /// Output stem for wasm-ld + diagnostic logs (`<stem>.wasm`).
    pub output_stem: String,
}

impl Default for LiftOpts {
    fn default() -> Self {
        Self {
            extra_objects: Vec::new(),
            extra_exports_passthrough: Vec::new(),
            memory_mode: MemoryMode::ImportMemory,
            // Must exceed real callback closure sizes because hitting the cap replaces
            // remaining deps with no-op stubs (`AZ_CB_MAX_DEPTH` overrides).
            max_recursive_depth: super::lift_settings::DEFAULT_CB_MAX_DEPTH,
            output_stem: "transitive-lift".to_string(),
        }
    }
}

/// Specifies a root function for [`RemillTranspiler::lift_with_transitive_deps`].
#[derive(Debug, Clone)]
pub struct TransitiveLiftRoot {
    pub fn_name: String,
    pub fn_addr: usize,
    pub fn_size: usize,
    pub sig: CallbackSignature,
    pub export_as: String,
    /// Additional `--export` symbols for boundary-lift shards (e.g. `sub_<canonical_hex>`).
    pub extra_exports: Vec<String>,
}

/// Internal work-queue item -- either a root with a caller-chosen export/signature or a
/// transitively reached dependency (`sub_<addr_hex>`).
#[derive(Debug)]
enum TransitiveLiftTarget {
    Root(TransitiveLiftRoot),
    Dep {
        name: String,
        addr: usize,
        size: usize,
    },
}

impl Default for RemillTranspiler {
    /// Construct a transpiler with default [`WebLiftSettings`].
    fn default() -> Self {
        Self::new(WebLiftSettings::default())
    }
}

impl Transpiler for RemillTranspiler {
    fn lift_function(
        &self,
        fn_name: &str,
        fn_addr: usize,
        fn_size: usize,
        kind: &str,
    ) -> Result<WasmModule, TranspileError> {
        // Transitive lift: pulls all reachable dependencies into the module, exporting the root
        // under `export_as` (e.g. `callback`) and leaving `__az_dep_<addr>` stripped by `--gc-sections`.
        // `kind` selects the wrapper signature (e.g. `"LayoutCallback"` adds `out_ptr` in `X8`/`RCX`).
        let sig = signature_for_callback_kind(kind);
        let root = TransitiveLiftRoot {
            fn_name: fn_name.to_string(),
            fn_addr,
            fn_size,
            sig,
            export_as: super::WASM_CALLBACK_EXPORT.to_string(),
            extra_exports: Vec::new(),
        };
        self.lift_with_transitive_deps(vec![root])
    }

    fn lift_and_link_framework(
        &self,
        functions: &[(String, usize, usize)],
    ) -> Result<WasmModule, TranspileError> {
        // Lift each function independently and link the resulting objects into one wasm module.
        if functions.is_empty() {
            return Err(TranspileError {
                fn_name: "azul-mini".into(),
                reason: "no framework functions provided".into(),
            });
        }
        let tools = self.tools("azul-mini")?;
        std::fs::create_dir_all(&self.scratch_dir).map_err(|e| TranspileError {
            fn_name: "azul-mini".into(),
            reason: format!("scratch dir: {e}"),
        })?;

        let mut object_paths: Vec<PathBuf> = Vec::with_capacity(functions.len());
        let mut exports: Vec<String> = Vec::with_capacity(functions.len());
        let lift_addr: u64 = 0x100000000;
        let arch_tag = host_arch_tag().ok_or_else(|| TranspileError {
            fn_name: "azul-mini".into(),
            reason: "unsupported host architecture".into(),
        })?;

        for (name, addr, size) in functions {
            let bytes: Vec<u8> =
                unsafe { std::slice::from_raw_parts(*addr as *const u8, *size).to_vec() };
            let hex = bytes_to_hex(&bytes);
            let stem = sanitize_filename(name);
            let ir_path = self.scratch_dir.join(format!("{}.ll", stem));
            run_tool(
                tools.remill_lift,
                &[
                    "--arch",
                    arch_tag,
                    "--os",
                    host_os_tag(),
                    "--address",
                    &format!("0x{:x}", lift_addr),
                    "--entry_address",
                    &format!("0x{:x}", lift_addr),
                    "--bytes",
                    &hex,
                    "--ir_out",
                    ir_path.to_str().expect("scratch path is utf-8"),
                ],
                name,
                &self.settings.temp_dir,
            )?;
            let obj_path = self.scratch_dir.join(format!("{}.o", stem));
            run_tool(
                tools.llc,
                &[
                    "-mtriple=wasm32-unknown-unknown",
                    "-filetype=obj",
                    "-O2",
                    "-o",
                    obj_path.to_str().expect("scratch path is utf-8"),
                    ir_path.to_str().expect("scratch path is utf-8"),
                ],
                name,
                &self.settings.temp_dir,
            )?;
            exports.push(remill_export_symbol(lift_addr));
            object_paths.push(obj_path);
        }

        let wasm_path = self.scratch_dir.join("azul-mini.wasm");
        let mut wasm_ld_args: Vec<String> = vec![
            "--no-entry".to_string(),
            "--allow-undefined".to_string(),
            "-o".to_string(),
            wasm_path.to_string_lossy().into_owned(),
        ];
        for e in &exports {
            wasm_ld_args.push(format!("--export={}", e));
        }
        for p in &object_paths {
            wasm_ld_args.push(p.to_string_lossy().into_owned());
        }
        let arg_refs: Vec<&str> = wasm_ld_args.iter().map(String::as_str).collect();
        run_tool(tools.wasm_ld, &arg_refs, "azul-mini", &self.settings.temp_dir)?;

        let wasm_bytes = std::fs::read(&wasm_path).map_err(|e| TranspileError {
            fn_name: "azul-mini".into(),
            reason: format!("read {}: {e}", wasm_path.display()),
        })?;

        Ok(WasmModule {
            content_hash: super::fnv1a64_hex(&wasm_bytes),
            bytes: wasm_bytes,
            exports,
            imports_from_mini: Vec::new(),
            used_boundaries: Vec::new(),
        })
    }

    fn lift_and_link_eventloop(
        &self,
        symbols: &[(String, usize, usize)],
    ) -> Result<WasmModule, TranspileError> {
        if symbols.is_empty() {
            return Err(TranspileError {
                fn_name: "azul-mini".into(),
                reason: "no eventloop symbols provided".into(),
            });
        }
        // Validate all eventloop signatures upfront, then lift each `AzStartup_*` symbol
        // as a `TransitiveLiftRoot` so cascade/layout dependencies are bundled into the mini wasm.
        let mut roots: Vec<TransitiveLiftRoot> = Vec::with_capacity(symbols.len());
        for (name, addr, size) in symbols {
            // Eventloop exports use explicit wrapper signatures; extra roots (e.g. state
            // deserializers reached via indirect dispatch) use generic `__az_dep_<addr>` wrappers.
            let (sig, export_as) = match signature_for_eventloop_fn(name) {
                Some(sig) => (sig, name.clone()),
                None => (
                    signature_for_callback_kind("Callback"),
                    format!("__az_dep_{:x}", addr),
                ),
            };
            roots.push(TransitiveLiftRoot {
                fn_name: name.clone(),
                fn_addr: *addr,
                fn_size: *size,
                sig,
                export_as,
                extra_exports: Vec::new(),
            });
        }

        // Ensure scratch dir exists before `emit_bump_helpers_object`, then bundle the
        // snapshot/reset helpers (`@0x40020`) via `extra_objects` and `extra_exports_passthrough`.
        std::fs::create_dir_all(&self.scratch_dir).map_err(|e| TranspileError {
            fn_name: "azul-mini".into(),
            reason: format!("scratch dir: {e}"),
        })?;
        let bump_obj_path = self.emit_bump_helpers_object()?;

        // Cap mini-wasm transitive closure at 4096 functions to accommodate cascade and layout deps.
        let opts = LiftOpts {
            extra_objects: vec![bump_obj_path],
            extra_exports_passthrough: vec![
                "AzStartup_snapshotBumpHeap".to_string(),
                "AzStartup_resetBumpHeap".to_string(),
            ],
            memory_mode: MemoryMode::OwnMemory,
            // `AZ_MINI_MAX_DEPTH=<N>` caps mini-wasm transitive depth for bisection (default 4096).
            max_recursive_depth: self.settings.mini_max_depth,
            output_stem: "azul-mini".to_string(),
        };

        let mut module = self.lift_with_transitive_deps_ex(roots, opts)?;
        // Preserve `used_boundaries` from the transitive lift so eventloop dependencies wire to shards.
        if !module.used_boundaries.is_empty() {
            eprintln!(
                "[azul-web]   eventloop: discovered {} boundary imports via transitive lift",
                module.used_boundaries.len(),
            );
        }
        // Preserve the original `imports_from_mini: Vec::new()`
        // shape — mini doesn't import from itself.
        module.imports_from_mini = Vec::new();
        Ok(module)
    }

    fn is_available(&self) -> bool {
        self.remill_lift.is_some()
            && self.llc.is_some()
            && self.opt.is_some()
            && self.llvm_link.is_some()
            && self.wasm_ld.is_some()
    }

    fn name(&self) -> &str {
        "RemillTranspiler (remill-lift-17 + llc + wasm-ld subprocess)"
    }
}

// Internal helpers outside the public `Transpiler` trait surface (bump helpers and merged compile).
impl RemillTranspiler {
    /// Lift one boundary symbol into a standalone wasm shard exporting `sub_<canonical_hex>`
    /// (`ptr (ptr state, i64 pc, ptr memory)`), keeping downstream boundaries as env imports.
    ///
    /// Uses an `AzBoundary_<hex>` wrapper prefix so `produce_object_from_lifted_ir` skips
    /// `alwaysinline` and `--gc-sections` does not strip the exported raw body.
    pub fn lift_boundary_to_wasm(
        &self,
        boundary_addr: usize,
    ) -> Result<BoundaryShard, TranspileError> {
        let table = symbol_table::get().ok_or_else(|| TranspileError {
            fn_name: format!("boundary_0x{:x}", boundary_addr),
            reason: "SymbolTable not installed — cannot lift boundary".into(),
        })?;
        let entry = table.lookup(boundary_addr).ok_or_else(|| TranspileError {
            fn_name: format!("boundary_0x{:x}", boundary_addr),
            reason: format!(
                "boundary canonical addr 0x{:x} not in SymbolTable",
                boundary_addr,
            ),
        })?;
        let canonical_name = entry.canonical_name.clone();
        let synth_hex = format!("{:x}", entry.synthetic_addr);
        let body_export = format!("sub_{}", synth_hex);
        let fn_size = if entry.size > 0 {
            entry.size
        } else {
            super::LIFT_READ_WINDOW
        };
        let canonical_addr = entry.canonical_addr;

        // `AzBoundary_` skips `alwaysinline`; `__az_dep_` keeps the wrapper unexported so
        // `--gc-sections` strips it while `extra_exports` anchors `sub_<canonical_hex>`.
        let wrapper_export = format!("__az_dep_AzBoundary_{}", synth_hex);
        let root = TransitiveLiftRoot {
            fn_name: canonical_name.clone(),
            fn_addr: boundary_addr,
            fn_size,
            sig: signature_for_callback_kind("Callback"),
            export_as: wrapper_export.clone(),
            extra_exports: vec![body_export.clone()],
        };

        let module = self.lift_with_transitive_deps(vec![root])?;

        Ok(BoundaryShard {
            canonical_addr,
            canonical_name,
            body_export,
            wrapper_export,
            content_hash: module.content_hash,
            wasm_bytes: module.bytes,
            transitive_boundaries: module.used_boundaries,
        })
    }

    /// Prepare `(patched_ir, helper_ir)` strings for [`Self::compile_merged_transitive_object`]
    /// without emitting `.o` files. When `tag_with_alwaysinline_all` is true, marks every
    /// `define ptr @sub_<hex>` as `alwaysinline` so `opt -O2` can SROA the State alloca.
    fn prepare_per_fn_irs(
        &self,
        fn_name: &str,
        fn_addr: usize,
        lift_addr: u64,
        sig: &CallbackSignature,
        export_as: &str,
        raw_lifted_ir: &str,
        tag_with_alwaysinline_all: bool,
    ) -> Result<(String, String), TranspileError> {
        std::fs::create_dir_all(&self.scratch_dir).map_err(|e| TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!("scratch dir: {e}"),
        })?;
        let stem = sanitize_filename(export_as);
        let _ = std::fs::write(
            self.scratch_dir.join(format!(
                "{}_{:x}.lifted.ll",
                sanitize_filename(fn_name),
                fn_addr
            )),
            raw_lifted_ir,
        );

        let lifted_ir = match symbol_table::get() {
            Some(table) => {
                let rewritten =
                    rewrite_sub_names_to_canonical(raw_lifted_ir, table, fn_addr, lift_addr);
                dedup_sub_declares(&rewritten)
            }
            None => raw_lifted_ir.to_string(),
        };
        let lifted_ir = tag_state_accesses(&lifted_ir, &self.settings);
        // Retarget IR header to wasm32 before `opt`/`llc` (see `retarget_to_wasm32`).
        let lifted_ir = retarget_to_wasm32(&lifted_ir);
        // Strip `noalias` from `sub_*` args (see `strip_noalias_from_sub_args`).
        let lifted_ir = strip_noalias_from_sub_args(&lifted_ir);

        // Fall back to image rebases for synthesized entries absent from `by_addr` so wrapper and body match.
        let canonical_entry_addr = symbol_table::get()
            .and_then(|t| {
                t.lookup(fn_addr)
                    .map(|e| {
                        t.resolve_synth(e.synthetic_addr)
                            .unwrap_or(e.synthetic_addr)
                    })
                    .or_else(|| t.native_to_synth(fn_addr))
            })
            .unwrap_or(fn_addr) as u64;

        let patched_ir = if export_as.starts_with("AzStartup_") || export_as.contains("AzBoundary_")
        {
            // Skip `alwaysinline` for `AzStartup_*` and `AzBoundary_*` roots (see `produce_object_from_lifted_ir`).
            lifted_ir.clone()
        } else if tag_with_alwaysinline_all {
            inject_alwaysinline_all_subs(&lifted_ir)
        } else {
            inject_alwaysinline(&lifted_ir, canonical_entry_addr)
        };
        let patched_ir_path = self.scratch_dir.join(format!("{}.patched.ll", stem));
        std::fs::write(&patched_ir_path, &patched_ir).map_err(|e| TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!("write patched IR: {e}"),
        })?;

        let branch_sym_names = parse_extern_sub_declares(&lifted_ir);
        let mut resolved_branches: Vec<ResolvedBranchExtern> =
            Vec::with_capacity(branch_sym_names.len());
        for sym_name in &branch_sym_names {
            let synth_addr = parse_sub_hex_as_addr(sym_name).unwrap_or(0);
            let classification = symbol_table::get()
                .and_then(|t| t.lookup_by_synth(synth_addr))
                .map(|e| e.classification);
            resolved_branches.push(ResolvedBranchExtern {
                sym_name: sym_name.clone(),
                classification,
            });
        }
        let helper_ir = emit_helper_ir(canonical_entry_addr, sig, &resolved_branches, export_as);
        let helper_ir = tag_state_accesses(&helper_ir, &self.settings);
        let helper_ir_path = self.scratch_dir.join(format!("{}.helper.ll", stem));
        std::fs::write(&helper_ir_path, &helper_ir).map_err(|e| TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!("write helper IR: {e}"),
        })?;

        Ok((patched_ir, helper_ir))
    }

    /// Compile `(patched_ir, helper_ir)` pairs into a single wasm32 `.o` via in-process
    /// `linkInModule` + `opt -O2` so `alwaysinline` functions inline across object boundaries.
    /// Requires the native compile path.
    fn compile_merged_transitive_object(
        &self,
        ir_pairs: &[(String, String)],
    ) -> Result<PathBuf, TranspileError> {
        if !self.use_native_remill() {
            return Err(TranspileError {
                fn_name: "transitive-merged".into(),
                reason: "merged compile requires AZ_NATIVE_REMILL=1".into(),
            });
        }
        // Flatten (patched, helper) pairs into a single &[&str] for
        // compile_to_wasm32_obj. parseIR runs once per input, then
        // linkInModule merges them all into the first.
        let mut all_irs: Vec<&str> = Vec::with_capacity(ir_pairs.len() * 2);
        for (patched, helper) in ir_pairs {
            all_irs.push(patched.as_str());
            all_irs.push(helper.as_str());
        }
        #[cfg(feature = "web-transpiler-static")]
        {
            let obj_bytes = super::native_remill::compile_to_wasm32_obj(&all_irs).map_err(|e| {
                TranspileError {
                    fn_name: "transitive-merged".into(),
                    reason: format!("native compile: {}", e),
                }
            })?;
            let obj_path = self.scratch_dir.join("transitive_merged.o");
            std::fs::write(&obj_path, &obj_bytes).map_err(|e| TranspileError {
                fn_name: "transitive-merged".into(),
                reason: format!("write {}: {e}", obj_path.display()),
            })?;
            Ok(obj_path)
        }
        #[cfg(not(feature = "web-transpiler-static"))]
        {
            let _ = all_irs;
            Err(TranspileError {
                fn_name: "transitive-merged".into(),
                reason: "web-transpiler-static feature required for merged compile".into(),
            })
        }
    }

    /// Emit hand-written IR for `AzStartup_snapshotBumpHeap() -> u32` and
    /// `AzStartup_resetBumpHeap(u32 snapshot) -> ()`.
    ///
    /// Reads/writes the shared bump pointer at fixed linear address `0x40020` (262176) so
    /// JS can snapshot and reset the bump heap across dispatch cycles.
    fn emit_bump_helpers_object(&self) -> Result<PathBuf, TranspileError> {
        let ir = r#"; M10-C1 — bump-heap snapshot / reset helpers.
target datalayout = "e-m:e-p:32:32-p10:8:8-p20:8:8-i64:64-n32:64-S128-ni:1:10:20"
target triple = "wasm32-unknown-unknown"

; The bump pointer lives at a FIXED shared linear address (0x40020 = 262176),
; NOT a per-module global — every wasm module (mini + each per-cb + layout)
; shares ONE bump heap. (A per-module `@__az_bump_ptr` global gave each module
; its own pointer; a per-cb copy was uninitialized/clobbered, so a cb that
; ALLOCATES — e.g. set_css_property's `vec![property]` — got 0 back and trapped
; in handle_alloc_error. hello-world's cb never allocated, hiding it.) 0x40020
; is in the diagnostic scratch band (alongside the bump diag at 0x40030, proven
; to survive the full run), below the data mirror (0x110000+).

define i32 @AzStartup_snapshotBumpHeap() {
  %v = load i32, ptr inttoptr (i64 262176 to ptr), align 4
  ret i32 %v
}

define void @AzStartup_resetBumpHeap(i32 %snapshot) {
  store i32 %snapshot, ptr inttoptr (i64 262176 to ptr), align 4
  ret void
}
"#;
        let obj_path = self.scratch_dir.join("bump_helpers.o");
        if self.use_native_remill() {
            #[cfg(feature = "web-transpiler-static")]
            {
                let obj_bytes =
                    super::native_remill::compile_to_wasm32_obj(&[ir]).map_err(|e| {
                        TranspileError {
                            fn_name: "bump_helpers".into(),
                            reason: format!("native compile: {}", e),
                        }
                    })?;
                std::fs::write(&obj_path, &obj_bytes).map_err(|e| TranspileError {
                    fn_name: "bump_helpers".into(),
                    reason: format!("write {}: {e}", obj_path.display()),
                })?;
                return Ok(obj_path);
            }
        }
        // Subprocess path: write .ll, opt + llc → .o.
        let ll_path = self.scratch_dir.join("bump_helpers.ll");
        std::fs::write(&ll_path, ir).map_err(|e| TranspileError {
            fn_name: "bump_helpers".into(),
            reason: format!("write {}: {e}", ll_path.display()),
        })?;
        let opt_path = self.scratch_dir.join("bump_helpers.opt.ll");
        let opt = self.opt.as_deref().ok_or_else(|| TranspileError {
            fn_name: "bump_helpers".into(),
            reason: "opt not found — set $LLVM_OPT or install LLVM 21".into(),
        })?;
        run_tool(
            opt,
            &[
                "-O2",
                "-S",
                ll_path.to_str().expect("scratch path is utf-8"),
                "-o",
                opt_path.to_str().expect("scratch path is utf-8"),
            ],
            "bump_helpers",
            &self.settings.temp_dir,
        )?;
        let llc = self.llc.as_deref().ok_or_else(|| TranspileError {
            fn_name: "bump_helpers".into(),
            reason: "llc not found — set $LLC or install LLVM 21".into(),
        })?;
        run_tool(
            llc,
            &[
                "-mtriple=wasm32-unknown-unknown",
                "-filetype=obj",
                "-O2",
                "-o",
                obj_path.to_str().expect("scratch path is utf-8"),
                opt_path.to_str().expect("scratch path is utf-8"),
            ],
            "bump_helpers",
            &self.settings.temp_dir,
        )?;
        Ok(obj_path)
    }
}

// ── helpers ─────────────────────────────────────────────────────────────

struct Tools<'a> {
    remill_lift: &'a Path,
    llc: &'a Path,
    wasm_ld: &'a Path,
}

/// Workspace root derived from `CARGO_MANIFEST_DIR` for probing bundled `third_party/` tools.
fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn discover_remill_lift(settings: &WebLiftSettings) -> Option<PathBuf> {
    if let Some(p) = settings.remill_lift_bin_text() {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    // Probe documented `third_party/` paths on Windows (override via `$REMILL_LIFT_BIN`).
    #[cfg(target_os = "windows")]
    {
        for c in [
            "third_party/remill-install/bin/remill-lift-17.exe",
            "third_party/remill-install/build/remill/bin/lift/remill-lift-17.exe",
            "third_party/remill/dependencies/install/bin/remill-lift-17.exe",
        ] {
            let ws = workspace_root().join(c);
            if ws.is_file() {
                return Some(ws);
            }
        }
    }
    let ws =
        workspace_root().join("third_party/remill-install/build/remill/bin/lift/remill-lift-17");
    if ws.is_file() {
        return Some(ws);
    }
    let candidates = [
        // Cwd-relative — covers the historical case where the binary
        // is run from the workspace root.
        "third_party/remill-install/build/remill/bin/lift/remill-lift-17",
        // Fallback for installed remill.
        "/usr/local/bin/remill-lift-17",
        "/opt/homebrew/bin/remill-lift-17",
    ];
    for c in candidates {
        let pb = PathBuf::from(c);
        if pb.is_file() {
            return Some(pb);
        }
    }
    None
}

fn discover_llc(settings: &WebLiftSettings) -> Option<PathBuf> {
    if let Some(p) = settings.llc.as_deref() {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    // Windows: LLVM 17 built from source by the remill superbuild.
    #[cfg(target_os = "windows")]
    {
        let ws = workspace_root().join("third_party/remill/dependencies/install/bin/llc.exe");
        if ws.is_file() {
            return Some(ws);
        }
    }
    let candidates = [
        "/opt/homebrew/opt/llvm@21/bin/llc",
        "/opt/homebrew/opt/llvm/bin/llc",
        "/usr/local/opt/llvm@21/bin/llc",
        "/usr/local/opt/llvm/bin/llc",
        "/usr/bin/llc",
    ];
    for c in candidates {
        let pb = PathBuf::from(c);
        if pb.is_file() {
            return Some(pb);
        }
    }
    None
}

fn discover_opt(settings: &WebLiftSettings) -> Option<PathBuf> {
    if let Some(p) = settings.llvm_opt.as_deref() {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    #[cfg(target_os = "windows")]
    {
        let ws = workspace_root().join("third_party/remill/dependencies/install/bin/opt.exe");
        if ws.is_file() {
            return Some(ws);
        }
    }
    let candidates = [
        "/opt/homebrew/opt/llvm@21/bin/opt",
        "/opt/homebrew/opt/llvm/bin/opt",
        "/usr/local/opt/llvm@21/bin/opt",
        "/usr/local/opt/llvm/bin/opt",
        "/usr/bin/opt",
    ];
    for c in candidates {
        let pb = PathBuf::from(c);
        if pb.is_file() {
            return Some(pb);
        }
    }
    None
}

fn discover_llvm_link(settings: &WebLiftSettings) -> Option<PathBuf> {
    if let Some(p) = settings.llvm_link.as_deref() {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    #[cfg(target_os = "windows")]
    {
        let ws = workspace_root().join("third_party/remill/dependencies/install/bin/llvm-link.exe");
        if ws.is_file() {
            return Some(ws);
        }
    }
    let candidates = [
        "/opt/homebrew/opt/llvm@21/bin/llvm-link",
        "/opt/homebrew/opt/llvm/bin/llvm-link",
        "/usr/local/opt/llvm@21/bin/llvm-link",
        "/usr/local/opt/llvm/bin/llvm-link",
        "/usr/bin/llvm-link",
    ];
    for c in candidates {
        let pb = PathBuf::from(c);
        if pb.is_file() {
            return Some(pb);
        }
    }
    None
}

fn discover_wasm_ld(settings: &WebLiftSettings) -> Option<PathBuf> {
    if let Some(p) = settings.wasm_ld.as_deref() {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    #[cfg(target_os = "windows")]
    {
        let ws = workspace_root().join("third_party/remill/dependencies/install/bin/wasm-ld.exe");
        if ws.is_file() {
            return Some(ws);
        }
    }
    let candidates = [
        "/opt/homebrew/opt/lld@21/bin/wasm-ld",
        "/opt/homebrew/opt/lld/bin/wasm-ld",
        "/usr/local/opt/lld@21/bin/wasm-ld",
        "/usr/local/opt/lld/bin/wasm-ld",
        "/usr/bin/wasm-ld",
    ];
    for c in candidates {
        let pb = PathBuf::from(c);
        if pb.is_file() {
            return Some(pb);
        }
    }
    None
}

fn discover_wasm_opt(settings: &WebLiftSettings) -> Option<PathBuf> {
    if let Some(p) = settings.wasm_opt.as_deref() {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    let candidates = [
        "/opt/homebrew/bin/wasm-opt",
        "/opt/homebrew/opt/binaryen/bin/wasm-opt",
        "/usr/local/bin/wasm-opt",
        "/usr/bin/wasm-opt",
    ];
    for c in candidates {
        let pb = PathBuf::from(c);
        if pb.is_file() {
            return Some(pb);
        }
    }
    None
}

/// Run `wasm-opt -Oz --strip-debug --strip-producers --vacuum`, returning `None` on failure
/// or when disabled via `AZ_REMILL_SKIP_WASM_OPT=1`.
fn postprocess_wasm_opt(
    input_path: &Path,
    fn_name: &str,
    settings: &WebLiftSettings,
) -> Option<Vec<u8>> {
    if settings.skip_wasm_opt {
        return None;
    }
    let wasm_opt = discover_wasm_opt(settings)?;
    let out_path = input_path.with_extension("opt.wasm");
    let out_path_str = out_path.to_str()?;
    let in_path_str = input_path.to_str()?;
    let in_len = std::fs::metadata(input_path).map(|m| m.len()).unwrap_or(0);
    let args: &[&str] = &[
        // Explicitly enable the post-MVP wasm features emitted by LLVM 21 / `wasm-ld`
        // (without `--all-features`) so `wasm-opt` accepts the module without introducing SIMD/threads/EH.
        "--enable-bulk-memory", // memory.copy/fill (LibcMemcpy memmove, memset)
        "--enable-sign-ext",    // i32.extend8_s etc. (LLVM default)
        "--enable-nontrapping-float-to-int", // i32.trunc_sat_f* (LLVM default)
        "--enable-mutable-globals", // mutable global (stack pointer)
        "--enable-multivalue",  // multi-value returns (sret lowering)
        "--enable-reference-types", // funcref table (indirect-call dispatch)
        "-Oz",
        "--strip-debug",
        "--strip-producers",
        "--vacuum",
        in_path_str,
        "-o",
        out_path_str,
    ];
    match run_tool(&wasm_opt, args, fn_name, &settings.temp_dir) {
        Ok(()) => {
            let bytes = std::fs::read(&out_path).ok()?;
            // Log size reduction for large linked modules (skipped for per-cb shards to avoid log spam).
            if in_len >= 256 * 1024 {
                let pct = if in_len > 0 {
                    100u64.saturating_sub(bytes.len() as u64 * 100 / in_len)
                } else {
                    0
                };
                eprintln!(
                    "[azul-web]   wasm-opt {}: {} -> {} bytes (-{}%)",
                    fn_name,
                    in_len,
                    bytes.len(),
                    pct,
                );
            }
            Some(bytes)
        }
        Err(e) => {
            // WARN, loudly: a fallback here means the served module is 2-5x
            // larger than it should be. Point at the likely cause + fix.
            eprintln!(
                "[azul-web] WARNING: wasm-opt FAILED for {} — serving UN-OPTIMIZED wasm ({} \
                 bytes, ~2-5x too large). Reason: {}. Likely a binaryen too old for the wasm \
                 features LLVM 21 emits; upgrade binaryen (see third_party/WEB_LIFTER_INSTALL.md) \
                 or set AZ_REMILL_SKIP_WASM_OPT=1 to silence intentionally.",
                fn_name, in_len, e.reason,
            );
            None
        }
    }
}

fn host_arch_tag() -> Option<&'static str> {
    if cfg!(target_arch = "aarch64") {
        Some("aarch64")
    } else if cfg!(target_arch = "x86_64") {
        Some("amd64")
    } else {
        None
    }
}

fn host_os_tag() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        // remill accepts "windows" too; default to "linux" for other unix-like
        // targets so the lift step doesn't reject the request.
        "linux"
    }
}

// Bare-`b imm26` tail shims are chained at `SymbolTable` build time and chased by `resolve_fn_ptr`.

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

/// Return the top-level symbol name emitted by `remill-lift` (`sub_<entry_addr>`).
fn remill_export_symbol(entry_addr: u64) -> String {
    format!("sub_{:x}", entry_addr)
}

/// Cache schema version; bump when transpiler IR generation or byte-rewrite logic changes
/// (remill binary changes are tracked separately by [`engine_fingerprint`]).
const LIFT_CACHE_VERSION: u32 = 9;

/// Fingerprint `(len, mtime)` of the `remill-lift-17` binary folded into cache keys
/// (`0` if the binary cannot be stat'd, falling back to version-only keying).
fn engine_fingerprint(settings: &WebLiftSettings) -> u64 {
    let path = settings
        .remill_lift_bin
        .clone()
        .map(std::path::PathBuf::from)
        .or_else(|| {
            // Mirror the default the subprocess path resolves to.
            which_remill_lift(settings)
        });
    let Some(path) = path else { return 0 };
    let Ok(meta) = std::fs::metadata(&path) else {
        return 0;
    };
    let len = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Fold len + mtime into one u64 (FNV-ish).
    let mut h: u64 = super::FNV_OFFSET_BASIS;
    for b in len.to_le_bytes().iter().chain(mtime.to_le_bytes().iter()) {
        h ^= *b as u64;
        h = h.wrapping_mul(super::FNV_PRIME);
    }
    h
}

/// Resolve the default `remill-lift-17` binary path for cache fingerprinting (`None` -> `0`).
fn which_remill_lift(settings: &WebLiftSettings) -> Option<PathBuf> {
    discover_remill_lift(settings)
}

// Preflight clean-lift audit: scan lifted IR for `@__remill_error` and `@__remill_missing_block`
// calls and summarize unexplained sites at startup (`AZ_PREFLIGHT=1` for full reporting).

/// `fn_name -> (unexplained_error_calls, missing_block_calls)` for the
/// current server process. Populated by [`preflight_scan`].
static PREFLIGHT: std::sync::OnceLock<
    std::sync::Mutex<std::collections::BTreeMap<String, (u32, u32)>>,
> = std::sync::OnceLock::new();

/// Corpus-wide counts of known-benign `__remill_error` sites (sNaN guards and `ud2`).
pub static PREFLIGHT_SNAN_SITES: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);
pub static PREFLIGHT_UD2_SITES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Count `@__remill_error` and `@__remill_missing_block` sites in `ir` and record unexplained
/// error sites under `fn_name`, filtering out known-benign traps:
/// - **sNaN guards**: conditional error gated by mantissa masks `4194303` (f32) / `2251799813685247` (f64).
/// - **ud2**: unconditional error advancing `NEXT_PC` by 2, capped by `0f 0b` (`ud2_in_bytes`) count.
fn preflight_scan(fn_name: &str, ir: &str, ud2_in_bytes: u32) {
    let mut snan = 0u32;
    let mut plus2 = 0u32;
    let mut other = 0u32;
    let mut missing = 0u32;
    let lines: Vec<&str> = ir.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if !line.contains("call ") {
            continue;
        }
        if line.contains("@__remill_missing_block") {
            missing += 1;
        }
        if !line.contains("@__remill_error") {
            continue;
        }
        let lo = i.saturating_sub(14);
        let window = &lines[lo..i];
        let is_snan = window.iter().any(|l| {
            (l.contains("and i32 ") && l.ends_with(", 4194303"))
                || (l.contains("and i64 ") && l.ends_with(", 2251799813685247"))
        });
        if is_snan {
            snan += 1;
            continue;
        }
        // Class 3: integer DIV/IDIV fault guards (divide-by-zero / overflow), identified by
        // the inlined semantic exit label (`...DIVrdxrax....exit`, `...IDIV....exit`).
        let hi = (i + 4).min(lines.len());
        let is_div_guard = lines[i..hi]
            .iter()
            .any(|l| l.contains("DIV") && l.contains(".exit"));
        if is_div_guard {
            snan += 1; // reported jointly as "guarded fault semantics"
            continue;
        }
        // Class 4: software-interrupt aborts (`int 29h`), identified by an `i32` store to `%state` base.
        // Class 5: `int3`/`int1`/`hlt` via `__remill_sync_hyper_call` (e.g. padding bytes in gap entries).
        let is_int_abort = window.iter().any(|l| {
            (l.contains("store i32 ") && l.contains(", ptr %state, align"))
                || l.contains("@__remill_sync_hyper_call")
        });
        if is_int_abort {
            snan += 1; // reported jointly as "guarded fault semantics"
            continue;
        }
        // ud2 shape: the error block advanced NEXT_PC by exactly 2 (the
        // `add i64 %x, 2` feeding the NEXT_PC store a few lines up).
        let is_plus2 = window.windows(2).any(|w| {
            w[0].contains("add i64 ")
                && w[0].ends_with(", 2")
                && w[1].contains("store i64 ")
                && w[1].contains("ptr %NEXT_PC")
        });
        if is_plus2 {
            plus2 += 1;
        } else {
            other += 1;
        }
    }
    // Bytes corroboration: only as many +2-shaped sites as real ud2s.
    let ud2 = plus2.min(ud2_in_bytes);
    let unexplained = other + (plus2 - ud2);
    PREFLIGHT_SNAN_SITES.fetch_add(snan, std::sync::atomic::Ordering::Relaxed);
    PREFLIGHT_UD2_SITES.fetch_add(ud2, std::sync::atomic::Ordering::Relaxed);
    if unexplained == 0 && missing == 0 {
        return;
    }
    let map = PREFLIGHT.get_or_init(|| std::sync::Mutex::new(std::collections::BTreeMap::new()));
    if let Ok(mut m) = map.lock() {
        let e = m.entry(fn_name.to_string()).or_insert((0, 0));
        // Keep the max across re-lifts of the same fn (cache hits re-scan).
        e.0 = e.0.max(unexplained);
        e.1 = e.1.max(missing);
    }
}

/// Count `0f 0b` (`ud2`) byte pairs to bound [`preflight_scan`] class-2 attribution.
fn count_ud2_pairs(bytes: &[u8]) -> u32 {
    bytes
        .windows(2)
        .filter(|w| w[0] == 0x0F && w[1] == 0x0B)
        .count() as u32
}

/// Count of functions Leaf-stubbed due to remill/llc crashes, reported by the startup lift audit.
static LIFT_FAILURES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Relocation-canonical cache telemetry: translated hits vs fresh lifts,
/// printed by the startup lift-audit so every run reports how warm the
/// canonical cache ran.
pub static RELOC_CACHE_HITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static RELOC_CACHE_LIFTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// AZ_RELOC_VERIFY self-check tallies (translation == fresh lift?).
pub static RELOC_VERIFY_OKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static RELOC_VERIFY_FAILS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn lift_failure_count() -> u32 {
    LIFT_FAILURES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Per-fn preflight counts for the startup lift-audit:
/// `(fn_name, remill_error_sites, missing_block_sites)`.
pub fn preflight_entries() -> Vec<(String, u32, u32)> {
    let Some(map) = PREFLIGHT.get() else {
        return Vec::new();
    };
    let Ok(m) = map.lock() else {
        return Vec::new();
    };
    m.iter().map(|(k, (e, mb))| (k.clone(), *e, *mb)).collect()
}

/// Print the accumulated preflight report. Call once at server startup (after
/// all lifts). No-op unless `AZ_PREFLIGHT` is set.
pub fn preflight_report(settings: &WebLiftSettings) {
    if !settings.preflight {
        return;
    }
    let Some(map) = PREFLIGHT.get() else {
        eprintln!(
            "[azul-web][preflight] CLEAN — 0 functions with __remill_error/__remill_missing_block"
        );
        return;
    };
    let Ok(m) = map.lock() else { return };
    let with_error: Vec<_> = m.iter().filter(|(_, (e, _))| *e > 0).collect();
    let with_missing: Vec<_> = m.iter().filter(|(_, (e, mb))| *e == 0 && *mb > 0).collect();
    let total_err: u32 = m.values().map(|(e, _)| e).sum();
    eprintln!(
        "[azul-web][preflight] {} fn(s) with __remill_ERROR ({} undecoded-instr call sites \
         total), {} fn(s) with only missing_block",
        with_error.len(),
        total_err,
        with_missing.len(),
    );
    // The red flags first (undecoded instructions = silent corruption risk).
    let mut errs: Vec<_> = with_error.into_iter().collect();
    errs.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    for (name, (e, mb)) in errs.iter().take(40) {
        eprintln!("[azul-web][preflight]   ✗ {e:>3} error  {mb:>3} missing  {name}");
    }
    if errs.is_empty() {
        eprintln!(
            "[azul-web][preflight]   ✓ no undecoded instructions — every function lifted cleanly"
        );
    }
}

/// Content-keyed cache path for compiled wasm32 `.o` files (keyed on post-rewrite IR,
/// helper IR, opt flag, IR-mutating env toggles, and engine fingerprint).
/// Returns `None` when caching is disabled or per-function diagnostics are active.
fn obj_cache_path(
    settings: &WebLiftSettings,
    engine_fp: u64,
    patched_ir: &str,
    helper_ir: &str,
    fn_name: &str,
    stem: &str,
    use_native: bool,
) -> Option<PathBuf> {
    if !settings.lift_cache || settings.no_lift_cache {
        return None;
    }
    // AZ_WRITE_TRACE, AZ_READ_TRACE, AZ_REG_TRACE, AZ_LOG_SELFLOOP_VAL, AZ_LOG_STORES,
    // AZ_TAG_UNREACHABLE, AZ_FUEL: a fn one of them matches is instrumented, never cached.
    for t in settings.instrumentation_targets().into_iter().flatten() {
        if t == "ALL"
            || t.split(',')
                .any(|s| !s.is_empty() && (fn_name.contains(s) || stem.contains(s)))
        {
            return None;
        }
    }
    fn fold(mut h: u64, bytes: &[u8]) -> u64 {
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(super::FNV_PRIME);
        }
        h
    }
    let mut h: u64 = super::FNV_OFFSET_BASIS;
    h = fold(h, patched_ir.as_bytes());
    h = fold(h, helper_ir.as_bytes());
    h = fold(h, opt_flag_for(settings, fn_name).as_bytes());
    // Per-fn opt-bisect: the bisect limit changes this fn's opt output
    // → key it so each AZ_BISECT_LIMIT re-lifts the matched fn (others stay cached).
    if let Some(b) = opt_bisect_arg(settings, fn_name) {
        h = fold(h, b.as_bytes());
    }
    h = fold(
        h,
        &[
            use_native as u8,
            settings.no_fix_sp as u8,
            settings.no_trap_selfloop as u8,
            // AZ_KEEP_ALIAS_SCOPE toggles the post-link alias-metadata strip
            // (default-on); it changes the opt input → must key the object.
            settings.keep_alias_scope as u8,
            // AZ_FULL_CS_RESTORE toggles unconditional X19-X28 restore in
            // enforce_sp_preservation → changes the post-opt IR → key it.
            settings.full_cs_restore as u8,
        ],
    );
    let dir = lift_cache_root(settings);
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join(format!(
        "{:016x}_v{}_e{:x}.o",
        h, LIFT_CACHE_VERSION, engine_fp,
    )))
}

/// Root directory for on-disk lift caches (`AZ_LIFT_CACHE_DIR`, defaulting to `$TMPDIR/az-lift-cache`).
fn lift_cache_root(settings: &WebLiftSettings) -> PathBuf {
    match &settings.lift_cache_dir {
        Some(p) => p.clone(),
        None => settings.temp_dir.join("az-lift-cache"),
    }
}

/// Exact-bytes on-disk cache path for `lift_fn` raw IR (keyed by rewritten bytes, synth
/// `lift_addr`, cache version, and engine fingerprint; clear via `AZ_LIFT_CACHE_CLEAR=1`,
/// disable via `AZ_NO_LIFT_CACHE=1`).
fn lift_cache_path(
    settings: &WebLiftSettings,
    engine_fp: u64,
    rewritten_bytes: &[u8],
    lift_addr: u64,
) -> PathBuf {
    let dir = lift_cache_root(settings);
    let key = format!(
        "{}_{:x}_v{}_e{:x}",
        super::fnv1a64_hex(rewritten_bytes),
        lift_addr,
        LIFT_CACHE_VERSION,
        engine_fp,
    );
    dir.join(format!("{key}.lifted.ll"))
}

// Relocation-canonical lift cache: hashes function bytes with relocatable fields zeroed and
// records `(old_target, symbol_identity)` manifests so cached raw IR translates across rebuilds
// and ASLR rebases. Translation/verification failures fall back to the exact-bytes key;
// currently x86-64 only.

#[cfg(target_arch = "x86_64")]
struct RelocSite {
    field_off: usize,
    width: u8,
    old_target: u64,
    /// "name+0x<off>" when the symbol table names the target,
    /// "$raw:<hex>" otherwise (keys per-layout, still translation-safe
    /// because old == new under an identical key).
    ident: String,
}

#[cfg(target_arch = "x86_64")]
struct RelocCanon {
    canonical: Vec<u8>,
    sites: Vec<RelocSite>,
}

/// Decode post-rewrite x86-64 bytes at `lift_addr` and canonicalize cross-function relocatable
/// fields while keeping intra-function branches intact. Returns `None` on decode anomalies.
#[cfg(target_arch = "x86_64")]
fn reloc_canonicalize(
    bytes: &[u8],
    lift_addr: u64,
    fn_addr: usize,
    table: Option<&symbol_table::SymbolTable>,
) -> Option<RelocCanon> {
    use iced_x86::{Decoder, DecoderOptions, Instruction, OpKind};
    let fn_lo = lift_addr;
    let fn_hi = lift_addr.checked_add(bytes.len() as u64)?;
    // synth → native within this image (targets outside the image get the
    // wrong native and simply fail the resolve → "$raw" identity).
    let bias = (fn_addr as u64).wrapping_sub(lift_addr);
    let mut canonical = bytes.to_vec();
    let mut sites: Vec<RelocSite> = Vec::new();
    // Image bounds for safe pointee reads (fingerprint identities).
    let img = super::lift_audit::native_image_range(fn_addr);
    let ident_for = |t: u64| -> String {
        if let Some(tab) = table {
            let native = t.wrapping_add(bias) as usize;
            if let Some(e) = tab.resolve(native) {
                // Duplicate-named monomorphizations cannot be uniquely identified by name or
                // 32-byte prologue fingerprint; return untemplateable so exact-bytes caching applies.
                if tab.name_is_ambiguous(&e.canonical_name) {
                    return format!("$raw:{t:x}");
                }
                let off = native.wrapping_sub(e.canonical_addr);
                if off < 0x1000 {
                    return format!("{}+0x{:x}", e.canonical_name, off);
                }
            }
            // Anonymous const data: identify as nearest-named-neighbor + offset, verified by a
            // 16-byte pointee fingerprint at translate time.
            if let (Some(e), Some((lo, hi))) = (tab.nearest_below(native), img) {
                let off = native.wrapping_sub(e.canonical_addr);
                let n64 = native as u64;
                if off < 0x100000
                    && n64 >= lo
                    && n64.saturating_add(16) <= hi
                    // An ambiguous neighbor name poisons the whole
                    // neighbor+offset identity — same reasoning as above.
                    && !tab.name_is_ambiguous(&e.canonical_name)
                {
                    let pointee = unsafe { std::slice::from_raw_parts(native as *const u8, 16) };
                    return format!(
                        "near:{}+0x{:x}:{}",
                        e.canonical_name,
                        off,
                        super::fnv1a64_hex(pointee),
                    );
                }
            }
        }
        format!("$raw:{t:x}")
    };
    let mut dec = Decoder::with_ip(64, bytes, lift_addr, DecoderOptions::NONE);
    let mut insn = Instruction::default();
    while dec.can_decode() {
        let pos = dec.position();
        dec.decode_out(&mut insn);
        if insn.is_invalid() {
            // int3 / 0x00 padding tails are normal; anything undecodable
            // before the end disqualifies canonicalization entirely.
            let rest = &bytes[pos..];
            if rest.iter().all(|b| *b == 0xCC || *b == 0x00) {
                break;
            }
            return None;
        }
        let co = dec.get_constant_offsets(&insn);
        // Near branches / calls with a relative immediate.
        let mut branch_target: Option<u64> = None;
        for i in 0..insn.op_count() {
            if matches!(
                insn.op_kind(i),
                OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
            ) {
                branch_target = Some(insn.near_branch_target());
            }
        }
        if let Some(t) = branch_target {
            if (t < fn_lo || t >= fn_hi) && co.has_immediate() {
                let off = pos + co.immediate_offset();
                let w = co.immediate_size();
                if off + w <= canonical.len() {
                    for b in &mut canonical[off..off + w] {
                        *b = 0;
                    }
                    sites.push(RelocSite {
                        field_off: off,
                        width: w as u8,
                        old_target: t,
                        ident: ident_for(t),
                    });
                }
            }
        }
        // RIP-relative memory operands (data refs, IAT-rewritten targets).
        if insn.is_ip_rel_memory_operand() {
            let t = insn.ip_rel_memory_address();
            if (t < fn_lo || t >= fn_hi) && co.has_displacement() {
                let off = pos + co.displacement_offset();
                let w = co.displacement_size();
                if off + w <= canonical.len() {
                    for b in &mut canonical[off..off + w] {
                        *b = 0;
                    }
                    sites.push(RelocSite {
                        field_off: off,
                        width: w as u8,
                        old_target: t,
                        ident: ident_for(t),
                    });
                }
            }
        }
        // Treat absolute 64-bit immediates as relocations only when positively named by the symbol table.
        for i in 0..insn.op_count() {
            if insn.op_kind(i) == OpKind::Immediate64 {
                let t = insn.immediate64();
                if t >= 0x10000 && (t < fn_lo || t >= fn_hi) && co.has_immediate() {
                    let id = ident_for(t);
                    if !id.starts_with("$raw:") {
                        let off = pos + co.immediate_offset();
                        let w = co.immediate_size();
                        if w == 8 && off + w <= canonical.len() {
                            for b in &mut canonical[off..off + w] {
                                *b = 0;
                            }
                            sites.push(RelocSite {
                                field_off: off,
                                width: 8,
                                old_target: t,
                                ident: id,
                            });
                        }
                    }
                }
            }
        }
    }
    Some(RelocCanon { canonical, sites })
}

/// Cache paths for the relocation-canonical key: hash of the canonical
/// bytes + the ordered site identities (+ size/version/engine). The synth
/// lift address is deliberately NOT part of the key.
#[cfg(target_arch = "x86_64")]
fn reloc_cache_paths(
    settings: &WebLiftSettings,
    engine_fp: u64,
    canon: &RelocCanon,
    fn_size: usize,
) -> (PathBuf, PathBuf) {
    let dir = lift_cache_root(settings);
    let mut idents = String::new();
    for s in &canon.sites {
        idents.push_str(&s.ident);
        idents.push('\0');
    }
    let key = format!(
        "r{}_{}_{:x}_v{}_e{:x}",
        super::fnv1a64_hex(&canon.canonical),
        super::fnv1a64_hex(idents.as_bytes()),
        fn_size,
        LIFT_CACHE_VERSION,
        engine_fp,
    );
    (
        dir.join(format!("{key}.lifted.ll")),
        dir.join(format!("{key}.manifest")),
    )
}

/// Token scanner for v6 templates: yields `(start, end, kind, value)` for `sub_<hex>` (`s`)
/// and 4+-digit decimal constants (`d`).
#[cfg(target_arch = "x86_64")]
fn reloc_next_token(b: &[u8], mut i: usize) -> Option<(usize, usize, u8, u64)> {
    while i < b.len() {
        if b[i..].starts_with(b"sub_") {
            let start = i;
            let mut j = i + 4;
            while j < b.len() && b[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j > i + 4 {
                if let Ok(v) = u64::from_str_radix(std::str::from_utf8(&b[i + 4..j]).ok()?, 16) {
                    return Some((start, j, b's', v));
                }
            }
            i = j.max(i + 4);
            continue;
        }
        let c = b[i];
        if c.is_ascii_digit()
            && (i == 0
                || (!b[i - 1].is_ascii_alphanumeric() && b[i - 1] != b'_' && b[i - 1] != b'.'))
        {
            let start = i;
            let mut j = i;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let followed_by = if j < b.len() { b[j] } else { 0 };
            if j - start >= 4
                && followed_by != b'.'
                && followed_by != b'e'
                && followed_by != b'E'
                && followed_by != b'x'
            {
                if let Ok(v) = std::str::from_utf8(&b[start..j]).ok()?.parse::<u64>() {
                    return Some((start, j, b'd', v));
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }
    None
}

/// Build a v6 relocation template manifest by diffing fresh lifts at two addresses:
/// varying tokens shift by `probe - lift`, mapping intra-fn slots to `@rel:` and external
/// slots to symbol identities. Returns `None` if lifts differ structurally or lack stable identities.
#[cfg(target_arch = "x86_64")]
fn reloc_templateize(
    ir: &str,
    probe_ir: &str,
    lift_addr: u64,
    probe_addr: u64,
    fn_len: usize,
    fn_addr: usize,
    table: Option<&symbol_table::SymbolTable>,
) -> Option<String> {
    let a = ir.as_bytes();
    let b = probe_ir.as_bytes();
    let delta = probe_addr.wrapping_sub(lift_addr);
    let bias = (fn_addr as u64).wrapping_sub(lift_addr);
    let img = super::lift_audit::native_image_range(fn_addr);
    // Verify symbol identities with 16 pointee bytes to catch duplicate-named monomorphizations;
    // reject low-entropy targets (e.g. zeroed `.bss`) that would false-match.
    let ident_for = |t: u64| -> Option<String> {
        let tab = table?;
        let native = t.wrapping_add(bias) as usize;
        let (lo, hi) = img?;
        let n64 = native as u64;
        if n64 < lo || n64.saturating_add(16) > hi {
            return None;
        }
        let pointee = unsafe { std::slice::from_raw_parts(native as *const u8, 16) };
        let mut seen = std::collections::HashSet::new();
        for byte in pointee {
            seen.insert(*byte);
        }
        if seen.len() < 4 {
            return None;
        }
        let fp = super::fnv1a64_hex(pointee);
        // Duplicate-named copies share prologues and fail fingerprint disambiguation; fall back to exact-bytes cache.
        if let Some(e) = tab.resolve(native) {
            if tab.name_is_ambiguous(&e.canonical_name) {
                return None;
            }
            let off = native.wrapping_sub(e.canonical_addr);
            if off < 0x1000 {
                return Some(format!("near:{}+0x{:x}:{}", e.canonical_name, off, fp));
            }
        }
        let e = tab.nearest_below(native)?;
        if tab.name_is_ambiguous(&e.canonical_name) {
            return None;
        }
        let off = native.wrapping_sub(e.canonical_addr);
        if off < 0x100000 {
            return Some(format!("near:{}+0x{:x}:{}", e.canonical_name, off, fp));
        }
        None
    };

    let mut slots = String::new();
    let mut ia = 0usize;
    let mut ib = 0usize;
    let mut prev_a_end = 0usize;
    let mut prev_b_end = 0usize;
    loop {
        let ta = reloc_next_token(a, ia);
        let tb = reloc_next_token(b, ib);
        match (ta, tb) {
            (None, None) => {
                if a[prev_a_end..] != b[prev_b_end..] {
                    return None;
                }
                break;
            }
            (Some((sa, ea, ka, va)), Some((sb, eb, kb, vb))) => {
                if ka != kb || a[prev_a_end..sa] != b[prev_b_end..sb] {
                    return None;
                }
                if va != vb {
                    if vb.wrapping_sub(va) != delta {
                        return None;
                    }
                    // Strict `< end` bound: `end` is the adjacent function's entry and shifts independently.
                    let rel = va.wrapping_sub(lift_addr);
                    // `@delta` shifts by this function's lift delta (valid for PC-arithmetic offsets);
                    // map probe-space `va` via probe bias to reject cross-function image addresses.
                    let in_image = img
                        .map(|(lo, hi)| {
                            let n = va.wrapping_add(bias);
                            n >= lo && n < hi
                        })
                        .unwrap_or(false);
                    let ident = if rel < fn_len as u64 {
                        format!("@rel:{rel:x}")
                    } else if !in_image && !(0x100000..0x6000000).contains(&va) {
                        format!("@delta:{va:x}")
                    } else {
                        ident_for(va)?
                    };
                    slots.push_str(&format!(
                        "{:x} {:x} {} {}\n",
                        sa,
                        ea - sa,
                        ka as char,
                        ident,
                    ));
                }
                prev_a_end = ea;
                prev_b_end = eb;
                ia = ea;
                ib = eb;
            }
            _ => return None,
        }
    }
    Some(format!("v6 {lift_addr:x} {fn_len:x}\n{slots}"))
}

/// Apply a v6 relocation template by substituting `@rel:` offsets and re-resolved symbol
/// identities (verified via `near:` pointee fingerprints) in descending byte order.
#[cfg(target_arch = "x86_64")]
fn reloc_translate(
    ir: &str,
    manifest: &str,
    new_lift_addr: u64,
    bytes: &[u8],
    fn_addr: usize,
    table: Option<&symbol_table::SymbolTable>,
) -> Option<String> {
    let fn_len = bytes.len();
    let new_img = super::lift_audit::native_image_range(fn_addr);
    let new_bias = (fn_addr as u64).wrapping_sub(new_lift_addr);
    let mut lines = manifest.lines();
    let header = lines.next()?;
    let mut h = header.split(' ');
    if h.next()? != "v6" {
        return None;
    }
    let _old_lift = u64::from_str_radix(h.next()?, 16).ok()?;
    let old_len = usize::from_str_radix(h.next()?, 16).ok()?;
    if old_len != fn_len {
        return None;
    }

    struct Slot {
        off: usize,
        len: usize,
        kind: u8,
        val: u64,
    }
    let mut slots: Vec<Slot> = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let mut f = line.splitn(4, ' ');
        let off = usize::from_str_radix(f.next()?, 16).ok()?;
        let len = usize::from_str_radix(f.next()?, 16).ok()?;
        let kind = f.next()?.bytes().next()?;
        let ident = f.next()?;
        let val = if let Some(rel_hex) = ident.strip_prefix("@rel:") {
            new_lift_addr.checked_add(u64::from_str_radix(rel_hex, 16).ok()?)?
        } else if let Some(va_hex) = ident.strip_prefix("@delta:") {
            let old_va = u64::from_str_radix(va_hex, 16).ok()?;
            old_va.wrapping_add(new_lift_addr.wrapping_sub(_old_lift))
        } else if let Some(rest) = ident.strip_prefix("near:") {
            let (name_off, fp_hex) = rest.rsplit_once(':')?;
            let (name, off_hex) = name_off.rsplit_once("+0x")?;
            let soff = u64::from_str_radix(off_hex, 16).ok()?;
            let e = table?.by_name(name)?;
            // Guard against entries with a native address and matching fingerprint but no synth assignment.
            if e.synthetic_addr < 0x1000 {
                return None;
            }
            let cand_synth = (e.synthetic_addr as u64).checked_add(soff)?;
            let cand_native = cand_synth.wrapping_add(new_bias);
            let (lo, hi) = new_img?;
            if cand_native < lo || cand_native.saturating_add(16) > hi {
                return None;
            }
            let pointee =
                unsafe { std::slice::from_raw_parts(cand_native as usize as *const u8, 16) };
            if super::fnv1a64_hex(pointee) != fp_hex {
                return None;
            }
            cand_synth
        } else {
            // Only fingerprinted identities are translatable; anything else
            // (including manifests from before the fingerprint upgrade) is
            // a miss.
            return None;
        };
        slots.push(Slot {
            off,
            len,
            kind,
            val,
        });
    }

    let src = ir.as_bytes();
    let mut out = src.to_vec();
    slots.sort_by(|x, y| y.off.cmp(&x.off));
    for s in &slots {
        if s.off + s.len > out.len() {
            return None;
        }
        let repl = match s.kind {
            b's' => format!("sub_{:x}", s.val),
            _ => s.val.to_string(),
        };
        out.splice(s.off..s.off + s.len, repl.bytes());
    }
    let out = String::from_utf8(out).ok()?;
    if !out.contains(&format!("@sub_{new_lift_addr:x}(")) {
        return None;
    }
    Some(out)
}

// `WebLiftSettings::opt_flag` controls `-O<level>` (`-O2` default; `AZ_OPT_LEVEL=0` still lifts validly).

/// Return per-function opt flag (`-O0` when `fn_name` matches `AZ_LOWOPT_FNS`, else global level).
fn opt_flag_for(settings: &WebLiftSettings, fn_name: &str) -> &'static str {
    if settings.lowopt_fns.iter().any(|s| fn_name.contains(s)) {
        "-O0"
    } else {
        settings.opt_flag
    }
}

/// Return `-opt-bisect-limit=<AZ_BISECT_LIMIT>` when `AZ_BISECT_FN` matches `fn_name`.
fn opt_bisect_arg(settings: &WebLiftSettings, fn_name: &str) -> Option<String> {
    let pat = settings.bisect_fn.as_deref()?;
    if pat.is_empty() || !fn_name.contains(pat) {
        return None;
    }
    let n = settings.bisect_limit.as_deref()?;
    Some(format!("-opt-bisect-limit={}", n.trim()))
}

fn sanitize_filename(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    // Truncate long sanitized Rust generic names and append a deterministic 64-bit FNV-1a hash
    // so scratch filenames stay within the 255-byte `NAME_MAX` limit without colliding.
    const MAX_STEM: usize = 160;
    if s.len() <= MAX_STEM {
        return s;
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // Truncate on a char boundary (sanitized output is ASCII, so byte == char,
    // but keep this correct regardless).
    let mut prefix = s;
    prefix.truncate(MAX_STEM);
    format!("{}_{:016x}", prefix, h)
}

/// Log the condition operand `%v` (`icmp eq i64 %v, 0`) to `0x40078` before empty self-loops trap.
fn inject_selfloop_value_log(opt_ir: &str) -> (String, u32) {
    let lines: Vec<&str> = opt_ir.lines().collect();
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$' | b'-');
    let mut selfloops: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for i in 0..lines.len() {
        let l = lines[i];
        if l.starts_with(char::is_whitespace) {
            continue;
        }
        if let Some((lbl, _)) = l.split_once(':') {
            if !lbl.is_empty()
                && lbl.bytes().all(is_ident)
                && i + 1 < lines.len()
                && lines[i + 1].trim() == format!("br label %{}", lbl)
            {
                selfloops.insert(lbl);
            }
        }
    }
    if selfloops.is_empty() {
        return (opt_ir.to_string(), 0);
    }
    let mut out = String::with_capacity(opt_ir.len() + 512);
    let mut cmp_v: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    let mut n = 0u32;
    for l in &lines {
        let t = l.trim();
        if let Some(eq) = t.find(" = icmp ") {
            let cname = &t[..eq];
            let toks: Vec<&str> = t[eq + 8..].split_whitespace().collect();
            if toks.len() >= 3 && toks[1] == "i64" {
                let op1 = toks[2].trim_end_matches(',');
                if op1.starts_with('%') && cname.starts_with('%') {
                    cmp_v.insert(cname, op1);
                }
            }
        }
        if t.starts_with("br i1 ") {
            let after = &t[6..];
            let c = after.split(',').next().map(str::trim).unwrap_or("");
            let mut hit = false;
            for (idx, _) in after.match_indices("label %") {
                let s = &after[idx + 7..];
                let end = s.bytes().position(|b| !is_ident(b)).unwrap_or(s.len());
                if selfloops.contains(&s[..end]) {
                    hit = true;
                    break;
                }
            }
            if hit {
                if let Some(v) = cmp_v.get(c) {
                    out.push_str(&format!(
                        "  store volatile i64 {}, ptr inttoptr (i64 262264 to ptr), align 8\n",
                        v
                    ));
                    n += 1;
                }
            }
        }
        out.push_str(l);
        out.push('\n');
    }
    (out, n)
}

/// Rewrite empty infinite self-loops (`LABEL:` -> `br label %LABEL`) into `unreachable`
/// so abort/folded-unreachable paths trap instead of hanging. Returns `(rewritten_ir, count)`.
fn rewrite_empty_self_loops(opt_ir: &str) -> (String, u32) {
    let lines: Vec<&str> = opt_ir.lines().collect();
    let mut out = String::with_capacity(opt_ir.len());
    let mut n = 0u32;
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        // Block label: a non-indented `LABEL:` (LLVM identifier), optionally
        // followed by a `; preds = ...` comment.
        let is_label = !line.starts_with(char::is_whitespace)
            && line.split_once(':').is_some_and(|(lbl, _)| {
                !lbl.is_empty()
                    && lbl.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$' | b'-')
                    })
            });
        if is_label {
            let lbl = line.split_once(':').unwrap().0;
            if i + 1 < lines.len() && lines[i + 1].trim() == format!("br label %{}", lbl) {
                out.push_str(line);
                out.push('\n');
                out.push_str("  unreachable\n");
                n += 1;
                i += 2;
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
        i += 1;
    }
    (out, n)
}

/// Insert `@__az_fuel()` ticks before terminators (and after PHIs) trapping at `AZ_FUEL_LIMIT` (default 200M).
fn inject_fuel(opt_ir: &str, settings: &WebLiftSettings) -> (String, u32) {
    // Global terminator id across fueled functions; traps record this gid at `0x40070` (`*.fuel.ll`).
    static FUEL_GID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let limit: u64 = settings.fuel_limit;
    let mut out = String::with_capacity(opt_ir.len() + opt_ir.len() / 4);
    let mut n: u32 = 0;
    for line in opt_ir.lines() {
        let t = line.trim_start();
        let is_term = t.starts_with("br ")
            || t.starts_with("ret ")
            || t == "ret void"
            || t.starts_with("switch ")
            || t == "unreachable"
            || t.starts_with("indirectbr ");
        if is_term {
            let gid = FUEL_GID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            out.push_str(&format!("  call void @__az_fuel(i32 {})\n", gid));
            n += 1;
        }
        out.push_str(line);
        out.push('\n');
    }
    // 0x40068 = tick counter; 0x40060 = "fuel tripped" flag; 0x40070 = id of
    // the last block executed (= the looping block on trip). Map 0x40070 to the
    // Nth `call @__az_fuel(i32 N)` in the saved `.fuel.ll`.
    out.push_str(&format!(
        "\ndefine internal void @__az_fuel(i32 %id) {{\nentry:\n  store volatile i32 %id, ptr \
         inttoptr (i64 262256 to ptr), align 4\n  %v = load i64, ptr inttoptr (i64 262248 to \
         ptr), align 8\n  %nn = add i64 %v, 1\n  store i64 %nn, ptr inttoptr (i64 262248 to ptr), \
         align 8\n  %o = icmp ugt i64 %nn, {limit}\n  br i1 %o, label %trap, label %ok\ntrap:\n  \
         store volatile i64 1, ptr inttoptr (i64 262240 to ptr), align 8\n  unreachable\nok:\n  \
         ret void\n}}\n"
    ));
    (out, n)
}

/// Tag each post-opt `unreachable` with `store volatile i64 (0x554e0000|id)` to `0x40050`
/// (`AZ_TAG_UNREACHABLE`), mapping `value & 0xffff` back to the Nth `unreachable` in `.untag.ll`.
fn inject_unreachable_tagging(opt_ir: &str) -> (String, u32) {
    let mut out = String::with_capacity(opt_ir.len() + 4096);
    let mut id: u32 = 0;
    for line in opt_ir.lines() {
        if line.trim_start() == "unreachable" {
            id += 1;
            let marker = 0x554e_0000_u64 | (id as u64);
            out.push_str(&format!(
                "  store volatile i64 {}, ptr inttoptr (i64 262224 to ptr), align 8\n",
                marker
            ));
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, id)
}

/// Instrument post-opt stores in `AZ_LOG_STORES` targets to log stack-window `[0x20000, 0x40000)`
/// writes to the `0x41000` ring with per-store IDs matching `.instr.ll`.
fn inject_store_logging(
    opt_ir: &str,
    deptag: u32,
    settings: &WebLiftSettings,
) -> (String, u32) {
    let mut out = String::with_capacity(opt_ir.len() + (1 << 17));
    let mut id: u32 = 0;
    // Upper bound of the logged-address window (default 0x30000 = the self/cache
    // page). Widen via AZ_LSWIN_HI (hex `0x..` or decimal) to trace stores in the
    // layout heap/stack that sit above 0x30000.
    let win_hi: u32 = settings.lswin_hi;
    // optional LOW bound — lets a trace target ONE region (e.g.
    // a caller frame at 0x2exxx) without per-loop SP-region (0xffxx) or heap
    // writes flooding the 3500-entry ring.
    let win_lo: u32 = settings.lswin_lo;
    // Optional static-order floor (`AZ_LSID_LO=N`) to trace only tail stores without flooding the ring.
    let id_lo: u32 = settings.lsid_lo;
    for line in opt_ir.lines() {
        // Log `(dest, value)` for stores or `(dest, length)` for memset/memcpy/memmove.
        if let Some((dest, valdef, valop)) = parse_logged_write(line, id) {
            let indent: String = line.chars().take_while(|c| *c == ' ').collect();
            if dest == "%SP" {
                // Log `%SP` slot updates under marker `0xF0000` to trace SP balance across calls.
                if let Some(def) = valdef {
                    out.push_str(&format!("{indent}{def}\n"));
                }
                out.push_str(&format!(
                    "{indent}call void @__az_logst(i32 983040, i32 {id}, i32 {valop})\n"
                ));
            } else {
                out.push_str(&format!("{indent}%azp_{id} = ptrtoint ptr {dest} to i32\n"));
                if let Some(def) = valdef {
                    out.push_str(&format!("{indent}{def}\n"));
                }
                out.push_str(&format!(
                    "{indent}call void @__az_logst(i32 %azp_{id}, i32 {id}, i32 {valop})\n"
                ));
            }
            id += 1;
        }
        out.push_str(line);
        out.push('\n');
    }
    // Ring layout: `0x41000` = `u32` total count; `0x41010 + k*16` = `(addr, id, deptag, val)`
    // for `k` in `0..3500` (`0x41010..0x4EAD0`, below stack base `0x50000`).
    // `val` = stored int / mem length / `0xDEADBEEF` (non-int) / `0xBEEF0000` (unknown mem len).
    out.push_str(&format!(
        "\ndefine internal void @__az_logst(i32 %addr, i32 %id, i32 %val) {{\nazentry:\n\x20 \
         %azlo = icmp uge i32 %addr, {win_lo}\n\x20 %azhi = icmp ult i32 %addr, {win_hi}\n\x20 \
         %azwin = and i1 %azlo, %azhi\n\x20 %azsp = icmp eq i32 %addr, 983040\n\x20 %azwin2 = or \
         i1 %azwin, %azsp\n\x20 %azidok = icmp uge i32 %id, {id_lo}\n\x20 %azin = and i1 %azwin2, \
         %azidok\n\x20 br i1 %azin, label %azdo, label %azout\nazdo:\n\x20 %azcntp = inttoptr i32 \
         266240 to ptr\n\x20 %azcnt = load volatile i32, ptr %azcntp, align 4\n\x20 %azcnt1 = add \
         i32 %azcnt, 1\n\x20 store volatile i32 %azcnt1, ptr %azcntp, align 4\n\x20 %azfull = \
         icmp uge i32 %azcnt, 3500\n\x20 br i1 %azfull, label %azout, label %azwr\nazwr:\n\x20 \
         %azoff = mul i32 %azcnt, 16\n\x20 %azea = add i32 %azoff, 266256\n\x20 %azep = inttoptr \
         i32 %azea to ptr\n\x20 store volatile i32 %addr, ptr %azep, align 4\n\x20 %azida = add \
         i32 %azea, 4\n\x20 %azidp = inttoptr i32 %azida to ptr\n\x20 store volatile i32 %id, ptr \
         %azidp, align 4\n\x20 %azdta = add i32 %azea, 8\n\x20 %azdtp = inttoptr i32 %azdta to \
         ptr\n\x20 store volatile i32 {deptag}, ptr %azdtp, align 4\n\x20 %azva = add i32 %azea, \
         12\n\x20 %azvp = inttoptr i32 %azva to ptr\n\x20 store volatile i32 %val, ptr %azvp, \
         align 4\n\x20 br label %azout\nazout:\n\x20 ret void\n}}\n"
    ));
    (out, id)
}

/// Decide whether `line` is a tracked write and, if so, return
/// `(dest_ptr_name, optional i32-value-materialization line, i32-value-operand)`.
/// Tracks `store iN`/`store <other>` and `memset/memcpy/memmove`.
fn parse_logged_write(line: &str, id: u32) -> Option<(String, Option<String>, String)> {
    let t = line.trim_start();
    if t.starts_with("store ") {
        let dest = parse_store_dest(line)?;
        let body = t.strip_prefix("store ").unwrap_or(t);
        let body = body.strip_prefix("volatile ").unwrap_or(body);
        for (ty, kind) in [("i64", 'T'), ("i32", 'O'), ("i16", 'Z'), ("i8", 'Z')] {
            if let Some(rest) = body.strip_prefix(&format!("{ty} ")) {
                if let Some(end) = rest.find(", ptr ") {
                    let v = rest[..end].trim();
                    let def = match kind {
                        'T' => format!("%azv_{id} = trunc i64 {v} to i32"),
                        'O' => format!("%azv_{id} = or i32 {v}, 0"),
                        _ => format!("%azv_{id} = zext {ty} {v} to i32"),
                    };
                    return Some((dest, Some(def), format!("%azv_{id}")));
                }
            }
        }
        // Float/vector-float stores: log lane-0 bit pattern (`800.0f32 == 0x44480000`).
        if let Some(rest) = body.strip_prefix("float ") {
            if let Some(end) = rest.find(", ptr ") {
                let v = rest[..end].trim();
                return Some((
                    dest,
                    Some(format!("%azv_{id} = bitcast float {v} to i32")),
                    format!("%azv_{id}"),
                ));
            }
        }
        for n in ["<2 x float>", "<3 x float>", "<4 x float>"] {
            if let Some(rest) = body.strip_prefix(&format!("{n} ")) {
                if let Some(end) = rest.find(", ptr ") {
                    let v = rest[..end].trim();
                    return Some((
                        dest,
                        Some(format!(
                            "%aze_{id} = extractelement {n} {v}, i32 0\n  %azv_{id} = bitcast \
                             float %aze_{id} to i32"
                        )),
                        format!("%azv_{id}"),
                    ));
                }
            }
        }
        // non-int store (ptr / f64 / wider vector): log addr but a sentinel value.
        return Some((dest, None, "3735928559".to_string())); // 0xDEADBEEF
    }
    if let Some(dest) = parse_memintrinsic_dest(line) {
        if let Some(len) = parse_memintrinsic_len(line) {
            return Some((
                dest,
                Some(format!("%azv_{id} = trunc i64 {len} to i32")),
                format!("%azv_{id}"),
            ));
        }
        return Some((dest, None, "3203399168".to_string())); // 0xBEEF0000
    }
    None
}

/// Extract the destination pointer `%name` of an `@llvm.memset/memcpy/memmove`
/// (or bare `@memset/@memcpy/@memmove`) call -- the first `%`-operand after `(`.
fn parse_memintrinsic_dest(line: &str) -> Option<String> {
    let t = line.trim_start();
    let is_mem = t.contains("@llvm.memset")
        || t.contains("@llvm.memcpy")
        || t.contains("@llvm.memmove")
        || t.contains("@memcpy(")
        || t.contains("@memset(")
        || t.contains("@memmove(");
    if !is_mem {
        return None;
    }
    let open = line.find('(')?;
    let rest = &line[open + 1..];
    let pct = rest.find('%')?;
    let name: String = rest[pct..]
        .chars()
        .take_while(|c| {
            *c == '%' || c.is_ascii_alphanumeric() || matches!(*c, '.' | '_' | '-' | '$')
        })
        .collect();
    if name.len() > 1 {
        Some(name)
    } else {
        None
    }
}

/// Extract the byte-length operand (`i64 <len>`) of a memset/memcpy/memmove --
/// the first `i64` argument.
fn parse_memintrinsic_len(line: &str) -> Option<String> {
    let open = line.find('(')?;
    let args = &line[open + 1..];
    let pos = args.find(" i64 ")?;
    let rest = &args[pos + 5..];
    let len: String = rest
        .chars()
        .take_while(|c| {
            *c == '%' || c.is_ascii_alphanumeric() || matches!(*c, '.' | '_' | '-' | '$')
        })
        .collect();
    if len.is_empty() {
        None
    } else {
        Some(len)
    }
}

/// Enforce callee-saved register and SP preservation around lifted calls for callees whose
/// lifted epilogue omits stack/register restores (e.g. multi-exit matches or early returns).
/// Snapshots callee-saved registers and SP from `%struct.State` before each call and restores
/// them on return when a leak is detected.
fn enforce_sp_preservation(opt_ir: &str, settings: &WebLiftSettings) -> (String, u32) {
    // AArch64 State offsets: X19..X28 (848..992 step 16), X29/FP (1008), SP (1040; X30/LR at
    // 1024 is caller-saved), plus callee-saved SIMD D8..D15 low-64s (144..256 step 16).
    // Index contract shared by both arch tables: 0..=9 = GPRs, 10 = FP, 11 = SP, 12.. = SIMD low-64s.
    #[cfg(target_arch = "aarch64")]
    const CS_OFFSETS: [u32; 20] = [
        // GPRs: X19..X28, X29/FP, SP
        848, 864, 880, 896, 912, 928, 944, 960, 976, 992, 1008, 1040,
        // SIMD: D8..D15 (low 64 bits of callee-saved V8..V15)
        144, 160, 176, 192, 208, 224, 240, 256,
    ];
    // Win64 callee-saved set: RBX, RSI, RDI, R12-R15 (indices 7..=9 pad with RBX to match the
    // FP/SP index contract), RBP (FP), RSP (SP), and XMM6-XMM13 low-64s (`16 + 6*64 = 400`, stride 64).
    #[cfg(target_arch = "x86_64")]
    const CS_OFFSETS: [u32; 20] = [
        2232, 2280, 2296, 2408, 2424, 2440, 2456, 2232, 2232,
        2232, // RBX,RSI,RDI,R12..R15,+pad
        2328, 2312, // RBP (FP), RSP (SP)
        400, 464, 528, 592, 656, 720, 784, 848, // XMM6..XMM13 low 64
    ];
    let mut out = String::with_capacity(opt_ir.len() + (1 << 16));
    // `AZ_SP_TRACE=1` (aarch64 only; dead-code-eliminated on x86-64): logs each wrapped call's
    // guest SP and X1 (State+560) to ring `0x78000` (2048 x 16B) with counter at `0x77FF0`.
    #[cfg(target_arch = "aarch64")]
    let sp_trace = settings.sp_trace;
    #[cfg(not(target_arch = "aarch64"))]
    let sp_trace = false;
    let mut k: u32 = 0;
    for line in opt_ir.lines() {
        if let Some((_res, state_arg)) = parse_sub_call(line) {
            let indent: String = line.chars().take_while(|c| *c == ' ').collect();
            for (j, off) in CS_OFFSETS.iter().enumerate() {
                out.push_str(&format!(
                    "{indent}%azg_{k}_{j} = getelementptr inbounds i8, ptr {state_arg}, i32 \
                     {off}\n{indent}%azv_{k}_{j} = load i64, ptr %azg_{k}_{j}, align 8\n"
                ));
            }
            if sp_trace {
                // %azv_{k}_11 = SP (CS_OFFSETS[11]=1040). Also load X1 (560) = content arg
                // candidate.
                out.push_str(&format!(
                    "{indent}%azx1g_{k} = getelementptr inbounds i8, ptr {state_arg}, i32 \
                     560\n{indent}%azx1v_{k} = load i64, ptr %azx1g_{k}, align \
                     8\n{indent}%azrc_{k} = load i32, ptr inttoptr (i32 491504 to ptr), align \
                     4\n{indent}%azrm_{k} = and i32 %azrc_{k}, 16383\n{indent}%azrmul_{k} = mul \
                     i32 %azrm_{k}, 16\n{indent}%azrsa_{k} = add i32 491520, \
                     %azrmul_{k}\n{indent}%azrsp_{k} = inttoptr i32 %azrsa_{k} to \
                     ptr\n{indent}%azrspv_{k} = trunc i64 %azv_{k}_11 to i32\n{indent}store \
                     volatile i32 %azrspv_{k}, ptr %azrsp_{k}, align 4\n{indent}%azrx1a_{k} = add \
                     i32 %azrsa_{k}, 4\n{indent}%azrx1p_{k} = inttoptr i32 %azrx1a_{k} to \
                     ptr\n{indent}%azrx1v_{k} = trunc i64 %azx1v_{k} to i32\n{indent}store \
                     volatile i32 %azrx1v_{k}, ptr %azrx1p_{k}, align 4\n{indent}%azrka_{k} = add \
                     i32 %azrsa_{k}, 8\n{indent}%azrkp_{k} = inttoptr i32 %azrka_{k} to \
                     ptr\n{indent}store volatile i32 {tgt}, ptr %azrkp_{k}, align \
                     4\n{indent}%azrc2_{k} = add i32 %azrc_{k}, 1\n{indent}store volatile i32 \
                     %azrc2_{k}, ptr inttoptr (i32 491504 to ptr), align 4\n",
                    tgt = line
                        .split("@sub_")
                        .nth(1)
                        .and_then(|s| s.split('(').next())
                        .and_then(|s| u64::from_str_radix(s.trim(), 16).ok())
                        .map(|v| v as u32)
                        .unwrap_or(0),
                ));
            }
            // Strip `tail ` from wrapped calls because save/restore stores follow the call.
            out.push_str(&line.replacen("tail call ptr @", "call ptr @", 1));
            out.push('\n');
            // Leak-gated restore: tail-jumps (`b <target>` -> `__az_indirect_dispatch`) share
            // the caller's frame and legitimately advance `SP_after > SP_before` while restoring
            // callee-saved registers themselves, so unconditional rollback clobbers live frames.
            // Restore non-SP registers only when `SP_after < snapshot`, and restore SP to
            // `snapshot + SP_RET_DELTA` only when `SP_after < snapshot + SP_RET_DELTA`
            // (`SP_RET_DELTA = 8` on x86-64 for the pushed return address; `0` on aarch64).
            #[cfg(target_arch = "x86_64")]
            const SP_RET_DELTA: i64 = 8;
            #[cfg(target_arch = "aarch64")]
            const SP_RET_DELTA: i64 = 0;
            out.push_str(&format!(
                "{indent}%azspa_{k} = load i64, ptr %azg_{k}_11, align 8\n{indent}%azsptgt_{k} = \
                 add i64 %azv_{k}_11, {delta}\n{indent}%azleak_{k} = icmp ult i64 %azspa_{k}, \
                 %azsptgt_{k}\n",
                delta = SP_RET_DELTA,
            ));
            for j in 0..CS_OFFSETS.len() {
                // Roll back SP (to `snapshot + SP_RET_DELTA`) and callee-saved registers when
                // `%azleak` triggers (`SP_after < snapshot + SP_RET_DELTA`); continuations
                // advancing SP keep their register state. `AZ_FULL_CS_RESTORE=1` restores GPRs
                // `0..=9` unconditionally.
                let full_gpr = j <= 9 && settings.full_cs_restore;
                if full_gpr {
                    out.push_str(&format!(
                        "{indent}store i64 %azv_{k}_{j}, ptr %azg_{k}_{j}, align 8\n"
                    ));
                } else {
                    // Roll SP (index 11) back to `snapshot + SP_RET_DELTA`; restore other slots to `snapshot`.
                    let tgt = if j == 11 {
                        format!("%azsptgt_{k}")
                    } else {
                        format!("%azv_{k}_{j}")
                    };
                    out.push_str(&format!(
                        "{indent}%aza_{k}_{j} = load i64, ptr %azg_{k}_{j}, align \
                         8\n{indent}%azs_{k}_{j} = select i1 %azleak_{k}, i64 {tgt}, i64 \
                         %aza_{k}_{j}\n{indent}store i64 %azs_{k}_{j}, ptr %azg_{k}_{j}, align 8\n"
                    ));
                }
            }
            k += 1;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, k)
}

/// Insert `RSP += 8` before each `ret ptr %memory` in synthetic helper stubs (x86-64 only)
/// to balance the return address pushed by the caller's `call`, skipping recursive forwarders
/// (`ret ptr %r_...`), `unreachable`, and `__remill_*`/`__az_indirect_dispatch` templates.
#[cfg(target_arch = "x86_64")]
fn inject_helper_ret_pop(stubs: &str) -> String {
    let sp_off: u64 = pcs::SP; // RSP at State+2312
    let mut out = String::with_capacity(stubs.len() + 1024);
    let mut k: u32 = 0;
    for line in stubs.lines() {
        if line.trim() == "ret ptr %memory" {
            let indent: String = line.chars().take_while(|c| *c == ' ').collect();
            out.push_str(&format!(
                "{indent}%azrp_{k}_p = getelementptr inbounds i8, ptr %state, i64 \
                 {sp_off}\n{indent}%azrp_{k}_v = load i64, ptr %azrp_{k}_p, align \
                 8\n{indent}%azrp_{k}_n = add i64 %azrp_{k}_v, 8\n{indent}store i64 %azrp_{k}_n, \
                 ptr %azrp_{k}_p, align 8\n"
            ));
            k += 1;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Emit volatile ring-buffer logging IR for `AZ_WRITE_TRACE` / `AZ_READ_TRACE` / `AZ_REG_TRACE`:
/// reads `counter_addr`, computes `counter & mask` (or `umin(counter, mask)` when `clamp` keeps
/// initial records), writes `(offset, value)` fields at `base_addr + index * stride`, and
/// increments the counter. `prefix` namespaces SSA temporaries.
fn emit_ring_record(
    k: u32,
    indent: &str,
    prefix: &str,
    counter_addr: u32,
    base_addr: u32,
    stride: u32,
    mask: u32,
    clamp: bool,
    fields: &[(u32, String)],
) -> String {
    let p = prefix;
    let mut s = format!(
        "{indent}%{p}c_{k} = load volatile i32, ptr inttoptr (i32 {counter_addr} to ptr), align \
         4\n"
    );
    if clamp {
        s.push_str(&format!(
            "{indent}%{p}cap_{k} = icmp ult i32 %{p}c_{k}, {mask}\n{indent}%{p}m_{k} = select i1 \
             %{p}cap_{k}, i32 %{p}c_{k}, i32 {mask}\n"
        ));
    } else {
        s.push_str(&format!("{indent}%{p}m_{k} = and i32 %{p}c_{k}, {mask}\n"));
    }
    s.push_str(&format!(
        "{indent}%{p}o_{k} = mul i32 %{p}m_{k}, {stride}\n{indent}%{p}sa_{k} = add i32 \
         {base_addr}, %{p}o_{k}\n"
    ));
    for (i, (off, val)) in fields.iter().enumerate() {
        if *off == 0 {
            s.push_str(&format!(
                "{indent}%{p}fp{i}_{k} = inttoptr i32 %{p}sa_{k} to ptr\n{indent}store volatile \
                 i32 {val}, ptr %{p}fp{i}_{k}, align 4\n"
            ));
        } else {
            s.push_str(&format!(
                "{indent}%{p}fa{i}_{k} = add i32 %{p}sa_{k}, {off}\n{indent}%{p}fp{i}_{k} = \
                 inttoptr i32 %{p}fa{i}_{k} to ptr\n{indent}store volatile i32 {val}, ptr \
                 %{p}fp{i}_{k}, align 4\n"
            ));
        }
    }
    s.push_str(&format!(
        "{indent}%{p}c2_{k} = add i32 %{p}c_{k}, 1\n{indent}store volatile i32 %{p}c2_{k}, ptr \
         inttoptr (i32 {counter_addr} to ptr), align 4\n"
    ));
    s
}

/// `AZ_WRITE_TRACE`: instrument guest writes (`store volatile i64` post-opt) to log
/// `(addr_lo32, val_lo32)` to ring `0xD0000` (16384 x 8B, counter `0xCFFF0`).
fn instrument_guest_writes(opt_ir: &str) -> (String, u32) {
    let mut out = String::with_capacity(opt_ir.len() + (1 << 14));
    let mut k: u32 = 0;
    for line in opt_ir.lines() {
        if let Some((ptr_op, val_op)) = parse_volatile_i64_store(line) {
            let indent: String = line.chars().take_while(|c| *c == ' ').collect();
            // On opt.ll the inlined guest write is `store volatile i64 %v, ptr %p`. Log (ptrtoint
            // %p, %v).
            out.push_str(&format!(
                "{indent}%wta_{k} = ptrtoint ptr {ptr_op} to i64\n{indent}%wtav_{k} = trunc i64 \
                 %wta_{k} to i32\n{indent}%wtvv_{k} = trunc i64 {val_op} to i32\n"
            ));
            out.push_str(&emit_ring_record(
                k,
                &indent,
                "wt",
                851952,
                851968,
                8,
                16383,
                false,
                &[(0, format!("%wtav_{k}")), (4, format!("%wtvv_{k}"))],
            ));
            k += 1;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, k)
}

/// Parse an opt.ll inlined guest write `[tail] store volatile i64 <val>, ptr <ptr>, align N, !...`,
/// returning (ptr_operand, val_operand). Skips host (State) stores (those are non-volatile) and
/// non-i64 widths. `None` if not a `store volatile i64`.
fn parse_volatile_i64_store(line: &str) -> Option<(String, String)> {
    let t = line.trim_start();
    if !t.starts_with("store volatile i64 ") {
        return None;
    }
    let rest = &t["store volatile i64 ".len()..];
    // rest = "<val>, ptr <ptr>, align N, !..."
    let comma = rest.find(", ptr ")?;
    let val_op = rest[..comma].trim().to_string();
    let after = &rest[comma + ", ptr ".len()..];
    // ptr operand runs up to the next comma (the `, align`).
    let ptr_end = after.find(',').unwrap_or(after.len());
    let ptr_op = after[..ptr_end].trim().to_string();
    // Only simple SSA ptr operands (ptrtoint needs a ptr value; inline `inttoptr(...)` exprs are
    // rare post-opt and skipped to keep IR valid).
    if !ptr_op.starts_with('%') || val_op.is_empty() {
        return None;
    }
    Some((ptr_op, val_op))
}

/// `AZ_READ_TRACE`: instrument `load volatile double` guest reads to log 32-bit addresses
/// to ring `0xE0000` (16384 x 4B, counter `0xDFFF0`).
fn instrument_guest_double_reads(opt_ir: &str) -> (String, u32) {
    let mut out = String::with_capacity(opt_ir.len() + (1 << 14));
    let mut k: u32 = 0;
    for line in opt_ir.lines() {
        if let Some(ptr_op) = parse_volatile_double_load(line) {
            let indent: String = line.chars().take_while(|c| *c == ' ').collect();
            out.push_str(&format!(
                "{indent}%rta_{k} = ptrtoint ptr {ptr_op} to i64\n{indent}%rtav_{k} = trunc i64 \
                 %rta_{k} to i32\n"
            ));
            out.push_str(&emit_ring_record(
                k,
                &indent,
                "rt",
                917488,
                917504,
                4,
                16383,
                false,
                &[(0, format!("%rtav_{k}"))],
            ));
            k += 1;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, k)
}

/// Parse an opt.ll inlined guest read `%X = load volatile double, ptr <ptr>, align N, !alias.scope !3 ...`,
/// returning the ptr operand (skips host State reads).
fn parse_volatile_double_load(line: &str) -> Option<String> {
    if !line.contains("!alias.scope !3") {
        return None;
    }
    let t = line.trim_start();
    let eq = t.find(" = ")?;
    let rhs = &t[eq + 3..];
    if !rhs.starts_with("load volatile double, ptr ") {
        return None;
    }
    let after = &rhs["load volatile double, ptr ".len()..];
    let ptr_end = after.find(',').unwrap_or(after.len());
    let ptr_op = after[..ptr_end].trim().to_string();
    if !ptr_op.starts_with('%') {
        return None;
    }
    Some(ptr_op)
}

/// `AZ_REG_TRACE`: log watched GPR stores (`reg_id@0`, `val_lo32@4`) to ring `0xF0000`
/// (8192 x 8B, counter `0xEFFF0`).
fn instrument_reg_stores(opt_ir: &str, settings: &WebLiftSettings) -> (String, u32) {
    let mut out = String::with_capacity(opt_ir.len() + (1 << 14));
    // `AZ_REG_TRACE_NOWRAP=1`: clamp index to `[0, 8191]` to preserve initial entry records.
    let nowrap = settings.reg_trace_nowrap;
    let mut k: u32 = 0;
    for line in opt_ir.lines() {
        if let Some((reg_id, val_op)) = parse_reg_store(line) {
            let indent: String = line.chars().take_while(|c| *c == ' ').collect();
            out.push_str(&format!("{indent}%gtv_{k} = trunc i64 {val_op} to i32\n"));
            // Record `(reg_id@0, val_lo32@4)`; `nowrap` preserves initial records instead of wrapping.
            out.push_str(&emit_ring_record(
                k,
                &indent,
                "gt",
                983024,
                983040,
                8,
                8191,
                nowrap,
                &[(0, format!("{reg_id}")), (4, format!("%gtv_{k}"))],
            ));
            k += 1;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, k)
}

/// Parse `store i64 <val>, ptr %X<n>|%SP, ...` for the watched GPRs; returns (reg_id, val_operand).
/// reg_id = the register number (0, 19..28); SP=99. Only SSA (`%`) values (= computed addresses);
/// skips constants/W-regs.
fn parse_reg_store(line: &str) -> Option<(u32, String)> {
    let t = line.trim_start();
    if !t.starts_with("store i64 ") {
        return None;
    }
    let rest = &t["store i64 ".len()..];
    let comma = rest.find(", ptr %")?;
    let val_op = rest[..comma].trim().to_string();
    if !val_op.starts_with('%') {
        return None;
    }
    let after = &rest[comma + ", ptr %".len()..];
    let reg_end = after.find(',').unwrap_or(after.len());
    let reg_name = &after[..reg_end];
    let reg_id: u32 = if reg_name == "SP" || reg_name == "RSP" || reg_name.starts_with("rsp.") {
        // aarch64 `%SP`; x86 `%RSP` (explicit SP ops) + inline `%rsp.i.iN` (push/pop geps).
        // Tracing ALL SP stores yields the SP trajectory through the fn → spot the drift.
        99
    } else if reg_name == "RAX" || reg_name == "EAX" {
        // x86 alloc-result/return reg → id 0 (mirrors aarch64 X0); traces the base value-flow.
        // remill emits `%EAX` (the 32-bit alias GEP) even for i64 RAX stores, so match BOTH.
        0
    } else if reg_name == "RCX" || reg_name == "ECX" {
        50
    // Win64 GPRs (RCX/RDX/R8/R9 + callee-saved RBX/RBP/RSI/RDI/R12-R15); match 32-bit and
    // 8-bit alias GEPs (`%EDX`, `%EBP`, `%R13B`) alongside 64-bit stores.
    } else if reg_name == "RDX" || reg_name == "EDX" {
        52
    } else if reg_name == "R8" || reg_name == "R8D" || reg_name == "R8B" {
        53
    } else if reg_name == "R9" || reg_name == "R9D" || reg_name == "R9B" {
        62
    } else if reg_name == "RBX" || reg_name == "EBX" || reg_name == "BL" {
        54
    } else if reg_name == "R12" || reg_name == "R12D" || reg_name == "R12B" {
        55
    } else if reg_name == "R14" || reg_name == "R14D" || reg_name == "R14B" {
        56
    } else if reg_name == "R13" || reg_name == "R13D" || reg_name == "R13B" {
        57
    } else if reg_name == "RBP" || reg_name == "EBP" {
        58
    } else if reg_name == "RSI" || reg_name == "ESI" {
        59
    } else if reg_name == "R15" || reg_name == "R15D" || reg_name == "R15B" {
        61
    } else if reg_name == "RDI" || reg_name == "EDI" {
        70
    } else if let Some(num) = reg_name.strip_prefix('X') {
        match num.parse::<u32>() {
            Ok(n) if n == 0 || (19..=28).contains(&n) => n,
            _ => return None,
        }
    } else {
        return None;
    };
    Some((reg_id, val_op))
}

/// Parse a lifted call (`@sub_<hex>`, `@__remill_function_call`, or `@__az_indirect_dispatch`),
/// returning `(result_ssa, state_arg_ssa)`. Indirect dispatchers are included because dispatched
/// targets may also leak guest SP or clobber callee-saved registers.
fn parse_sub_call(line: &str) -> Option<(String, String)> {
    let t = line.trim_start();
    let res_end = t.find(" = ")?;
    let res = &t[..res_end];
    if !res.starts_with('%') {
        return None;
    }
    let rest = &t[res_end + 3..];
    let rest = rest.strip_prefix("tail ").unwrap_or(rest);
    let rest = rest.strip_prefix("call ptr @")?;
    // Match `@sub_<hex>`, `@__remill_function_call`, and `@__az_indirect_dispatch` (which all take
    // `ptr %state` as arg 0) so dispatched callees preserve SP and callee-saved registers (`X19`/sret).
    if !(rest.starts_with("sub_")
        || rest.starts_with("__remill_function_call")
        || rest.starts_with("__az_indirect_dispatch"))
    {
        return None;
    }
    let paren = rest.find('(')?;
    let args = &rest[paren + 1..];
    let args = args.strip_prefix("ptr ").unwrap_or(args);
    let args = args.strip_prefix("nonnull ").unwrap_or(args);
    if !args.starts_with('%') {
        return None;
    }
    let name: String = args
        .chars()
        .take_while(|c| {
            *c == '%' || c.is_ascii_alphanumeric() || matches!(*c, '.' | '_' | '-' | '$')
        })
        .collect();
    if name.len() > 1 {
        Some((res.to_string(), name))
    } else {
        None
    }
}

/// Extract the destination `%name` of an LLVM `store` (the first `, ptr %` operand).
fn parse_store_dest(line: &str) -> Option<String> {
    if !line.trim_start().starts_with("store ") {
        return None;
    }
    let pos = line.find(", ptr %")?;
    let start = pos + ", ptr ".len(); // points at '%'
    // LLVM unquoted local identifiers allow `[-a-zA-Z$._][-a-zA-Z$._0-9]*` (including `-` and `$`).
    let name: String = line[start..]
        .chars()
        .take_while(|c| {
            *c == '%' || c.is_ascii_alphanumeric() || matches!(*c, '.' | '_' | '-' | '$')
        })
        .collect();
    if name.len() > 1 {
        Some(name)
    } else {
        None
    }
}

/// Add `alwaysinline` to `define ptr @sub_<lift_addr>` so `opt -O2` inlines the lifted body
/// into the callback wrapper and SROA can promote the `%struct.State` alloca. Leaves external
/// `declare` lines untouched.
fn inject_alwaysinline(ir: &str, lift_addr: u64) -> String {
    let needle = format!("define ptr @sub_{:x}(", lift_addr);
    let mut out = String::with_capacity(ir.len() + 32);
    for line in ir.lines() {
        if line.starts_with(&needle) && line.ends_with(") {") {
            // Insert `alwaysinline` between `)` and `{`.
            let without_brace = &line[..line.len() - 1]; // strip trailing `{`
            out.push_str(without_brace.trim_end());
            out.push_str(" alwaysinline {");
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// Mark every `define ptr @sub_<hex>` in `ir` as `alwaysinline` for merged-module compilation
/// so `opt -O2` can SROA `%struct.State` across dependencies (requires an acyclic call graph).
fn inject_alwaysinline_all_subs(ir: &str) -> String {
    let mut out = String::with_capacity(ir.len() + 4 * 1024);
    for line in ir.lines() {
        // Match `define ptr @sub_<hex>(... ) {` with no existing
        // attribute keywords between `)` and `{` (a defensive check
        // for already-tagged lines from re-running the pass).
        if let Some(after_sig) = line.find(") {") {
            let prefix = &line[..after_sig];
            let suffix = &line[after_sig..]; // ") {"
            let trimmed = prefix.trim_start();
            if trimmed.starts_with("define ptr @sub_") && !prefix.contains(" alwaysinline") {
                out.push_str(prefix);
                out.push_str(") alwaysinline {");
                // Skip the original `) {` since we just wrote
                // `) alwaysinline {`.
                let _ = suffix;
                out.push('\n');
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

// High alias-scope metadata IDs chosen to avoid collisions with remill IR; `llvm-link` merges
// identical string-named metadata nodes across helper and lifted modules.
const AZ_DOMAIN_MD_ID: u32 = 90001;
const AZ_GUEST_SCOPE_MD_ID: u32 = 90002;
const AZ_HOST_SCOPE_MD_ID: u32 = 90003;
const AZ_GUEST_LIST_MD_ID: u32 = 90004;
const AZ_HOST_LIST_MD_ID: u32 = 90005;

/// Emit the per-function helper IR module containing `alwaysinline` `__remill_*` memory/control
/// intrinsics, the callback wrapper over `%struct.State` and `%stack_buf`, and stub bodies for
/// resolved branch externs.
fn emit_helper_ir(
    lift_addr: u64,
    sig: &CallbackSignature,
    branch_externs: &[ResolvedBranchExtern],
    export_as: &str,
) -> String {
    // Guest-ABI State geometry — see the `pcs` module (aarch64 AAPCS64
    // vs x86-64 Windows-x64 values).
    let sp_off: u64 = pcs::SP;
    // Positional arg slots the helper bodies read (X<n> on aarch64;
    // RCX/RDX/R8/R9 on x86-64 — NON-contiguous in the State struct,
    // so `x0_off + 16·n` arithmetic is no longer valid).
    let x0_off: u64 = pcs::ARG[0];
    let arg1_off: u64 = pcs::ARG[1];
    let arg2_off: u64 = pcs::ARG[2];
    let arg3_off: u64 = pcs::ARG[3];
    // Scalar return slot (`X0` on aarch64, `RAX` on x86-64); bodies store results here and load args from `ARG[n]`.
    let ret_off: u64 = pcs::RET;
    let ret_hi_off: u64 = pcs::RET_HI;
    // State alloca size — covers the full State struct, rounded up to
    // a multiple of 16 for alignment (1088 on aarch64, 3520 on x86-64).
    let state_size: u64 = pcs::STATE_SIZE;
    // 128 KiB linear-memory scratch buffer (`%stack_buf`) for SP-relative guest spills:
    // 32 KiB underflowed deep call chains, while 512 KiB exceeded the 128 KiB shadow-stack slot.
    let stack_size: u64 = pcs::STACK_BUF_SIZE;
    // Seed guest SP at top of `%stack_buf` on aarch64, or `SP_HEADROOM` bytes below top on Win64
    // so the return slot, shadow space, stack args, and `ByValCopyPtr` copies stay in bounds.
    let sp_init_off: u64 = stack_size - pcs::SP_HEADROOM;
    let (params, prologue) = emit_wrapper_args_and_prologue(sig);
    let (ret_ty, ret_code) = emit_wrapper_return(sig);
    // Emit bodies for resolved branch externs by `SymbolTable` classification:
    // `Noop` leaves memory unchanged; `BumpAlloc*`/`BumpRealloc` advance the shared bump pointer
    // at `0x40020` (zero-initializing allocations and leaking old blocks); `BumpDealloc` is a no-op;
    // `CallIndirect*` and `ResolveCallback` bridge to `__indirect_function_table` and JS.
    let mut branch_stubs = String::new();
    for ext in branch_externs {
        // SSA-name suffix: derive from the sym_name's hex. After
        // canonicalization there's no `.N` to strip, so a single
        // address-based suffix is unique across call sites.
        let n_suffix = ext.sym_name.as_str();
        match ext.classification {
            // `Recursable`: no helper body needed; `wasm-ld` binds to the sibling `.o` definition.
            Some(SymFnClass::Recursable) => {}
            // `BoundaryImport`: leave undefined so `--allow-undefined` emits an `env.sub_<hex>` import wired by `loader.js`.
            Some(SymFnClass::BoundaryImport) => {}
            // `BumpAllocWinHeap` (`ARG[2]` size) / `BumpAlloc` (`ARG[0]` size): advance the
            // shared bump pointer at `0x40020` and `memset(0)` the fresh block.
            Some(SymFnClass::BumpAllocWinHeap) => {
                branch_stubs.push_str(&format!(
                    "; bump-allocator body for {sym} (HeapAlloc arg shape: size in arg3)
                     define linkonce_odr ptr @{sym}(ptr %state, i64 %pc, ptr %memory) alwaysinline \
                     {{
                         %x0_p_{n} = getelementptr inbounds i8, ptr %state, i64 {size_off}
                         %size_{n} = load i64, ptr %x0_p_{n}, align 8
                         store volatile i64 %size_{n}, ptr inttoptr (i64 262192 to ptr), align 8
                         %dbgc_{n} = load volatile i64, ptr inttoptr (i64 262200 to ptr), align 8
                         %dbgcp_{n} = add i64 %dbgc_{n}, 1
                         store volatile i64 %dbgcp_{n}, ptr inttoptr (i64 262200 to ptr), align 8
                         %size_a_{n} = add i64 %size_{n}, 7
                         %size_aligned_{n} = and i64 %size_a_{n}, -8
                         %old_{n} = load i32, ptr inttoptr (i64 262176 to ptr), align 4
                         %old_i64_{n} = zext i32 %old_{n} to i64
                         %new_i64_{n} = add i64 %old_i64_{n}, %size_aligned_{n}
                         %new_{n} = trunc i64 %new_i64_{n} to i32
                         store i32 %new_{n}, ptr inttoptr (i64 262176 to ptr), align 4
                         %ret_p_{n} = getelementptr inbounds i8, ptr %state, i64 {ret_off}
                         store i64 %old_i64_{n}, ptr %ret_p_{n}, align 8
                         store volatile i64 %old_i64_{n}, ptr inttoptr (i64 262208 to ptr), align 8
                         %dest_p_{n} = inttoptr i32 %old_{n} to ptr
                         call void @llvm.memset.p0.i64(ptr %dest_p_{n}, i8 0, i64 \
                     %size_aligned_{n}, i1 false)
                         ret ptr %memory
                     }}
",
                    sym = ext.sym_name,
                    n = n_suffix,
                    size_off = arg2_off,
                    ret_off = ret_off,
                ));
            }
            Some(SymFnClass::BumpAlloc) => {
                branch_stubs.push_str(&format!(
                    "; bump-allocator body for {sym}\ndefine linkonce_odr ptr @{sym}(ptr %state, \
                     i64 %pc, ptr %memory) alwaysinline {{\n  %x0_p_{n} = getelementptr inbounds \
                     i8, ptr %state, i64 {x0_off}\n  %size_{n} = load i64, ptr %x0_p_{n}, align \
                     8\n  store volatile i64 %size_{n}, ptr inttoptr (i64 262192 to ptr), align \
                     8\n  %dbgc_{n} = load volatile i64, ptr inttoptr (i64 262200 to ptr), align \
                     8\n  %dbgcp_{n} = add i64 %dbgc_{n}, 1\n  store volatile i64 %dbgcp_{n}, ptr \
                     inttoptr (i64 262200 to ptr), align 8\n  %size_a_{n} = add i64 %size_{n}, \
                     7\n  %size_aligned_{n} = and i64 %size_a_{n}, -8\n  %old_{n} = load i32, ptr \
                     inttoptr (i64 262176 to ptr), align 4\n  %old_i64_{n} = zext i32 %old_{n} to \
                     i64\n  %new_i64_{n} = add i64 %old_i64_{n}, %size_aligned_{n}\n  %new_{n} = \
                     trunc i64 %new_i64_{n} to i32\n  store i32 %new_{n}, ptr inttoptr (i64 \
                     262176 to ptr), align 4\n  %ret_p_{n} = getelementptr inbounds i8, ptr \
                     %state, i64 {ret_off}\n  store i64 %old_i64_{n}, ptr %ret_p_{n}, align 8\n  \
                     store volatile i64 %old_i64_{n}, ptr inttoptr (i64 262208 to ptr), align 8\n  \
                     %dest_p_{n} = inttoptr i32 %old_{n} to ptr\n  call void \
                     @llvm.memset.p0.i64(ptr %dest_p_{n}, i8 0, i64 %size_aligned_{n}, i1 \
                     false)\n  ret ptr %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    x0_off = x0_off,
                    ret_off = ret_off,
                ));
            }
            // `HashmapRandomKeys`: return fixed non-zero SipHash keys in `X0:X1` / `RAX:RDX`
            // (`getentropy` cannot lift, and zero keys make `RandomState` degenerate).
            Some(SymFnClass::HashmapRandomKeys) => {
                branch_stubs.push_str(&format!(
                    "; std hashmap_random_keys → fixed SipHash seed for {sym}\ndefine \
                     linkonce_odr ptr @{sym}(ptr %state, i64 %pc, ptr %memory) alwaysinline {{\n  \
                     %k0p_{n} = getelementptr inbounds i8, ptr %state, i64 {x0_off}\n  store i64 \
                     11400714819323198485, ptr %k0p_{n}, align 8\n  %k1p_{n} = getelementptr \
                     inbounds i8, ptr %state, i64 {x1_off}\n  store i64 14029467366897019727, ptr \
                     %k1p_{n}, align 8\n  ret ptr %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    // ScalarPair return slots: `X0:X1` on aarch64, `RAX:RDX` on x86-64.
                    x0_off = ret_off,
                    x1_off = ret_hi_off,
                ));
            }
            // `EnvVarOs`: zero-fill the 24-byte `Option<OsString>` sret buffer (`ARG[0]` / `RCX`)
            // to return `None` (null-pointer niche) and echo the sret pointer in `RAX`.
            // `ChkStk`: empty no-op preserving `RAX` untouched (`sub rsp, rax` follows the call).
            Some(SymFnClass::ChkStk) => {
                branch_stubs.push_str(&format!(
                    "; __chkstk/_alloca_probe no-op (RAX left untouched: caller does `sub rsp, \
                     rax`) for {sym}\ndefine linkonce_odr ptr @{sym}(ptr %state, i64 %pc, ptr \
                     %memory) alwaysinline {{\n  ret ptr %memory\n}}\n",
                    sym = ext.sym_name,
                ));
            }
            Some(SymFnClass::EnvVarOs) => {
                branch_stubs.push_str(&format!(
                    "; std::env::var_os → None (no process environment in wasm) for {sym}\ndefine \
                     linkonce_odr ptr @{sym}(ptr %state, i64 %pc, ptr %memory) alwaysinline {{\n  \
                     %sretp_{n} = getelementptr inbounds i8, ptr %state, i64 {x0_off}\n  \
                     %sret64_{n} = load i64, ptr %sretp_{n}, align 8\n  %sret32_{n} = trunc i64 \
                     %sret64_{n} to i32\n  %dst_{n} = inttoptr i32 %sret32_{n} to ptr\n  store \
                     i64 0, ptr %dst_{n}, align 8\n  %d8_{n} = getelementptr inbounds i8, ptr \
                     %dst_{n}, i64 8\n  store i64 0, ptr %d8_{n}, align 8\n  %d16_{n} = \
                     getelementptr inbounds i8, ptr %dst_{n}, i64 16\n  store i64 0, ptr \
                     %d16_{n}, align 8\n  %retp_{n} = getelementptr inbounds i8, ptr %state, i64 \
                     {ret_off}\n  store i64 %sret64_{n}, ptr %retp_{n}, align 8\n  ret ptr \
                     %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    x0_off = x0_off,
                    ret_off = ret_off,
                ));
            }
            // `BumpRealloc` (`old_ptr`, `old_size`, `align`, `new_size`): allocate fresh block,
            // copy `min(old_size, new_size)` bytes, and leak the old block.
            Some(SymFnClass::BumpRealloc) => {
                branch_stubs.push_str(&format!(
                    "; bump-realloc body for {sym}\ndefine linkonce_odr ptr @{sym}(ptr %state, \
                     i64 %pc, ptr %memory) alwaysinline {{\n  %x0_p_{n} = getelementptr inbounds \
                     i8, ptr %state, i64 {x0_off}\n  %old_ptr_i64_{n} = load i64, ptr %x0_p_{n}, \
                     align 8\n  %old_ptr_i32_{n} = trunc i64 %old_ptr_i64_{n} to i32\n  \
                     %old_ptr_p_{n} = inttoptr i32 %old_ptr_i32_{n} to ptr\n  %x1_p_{n} = \
                     getelementptr inbounds i8, ptr %state, i64 {x1_off}\n  %old_size_{n} = load \
                     i64, ptr %x1_p_{n}, align 8\n  %x3_p_{n} = getelementptr inbounds i8, ptr \
                     %state, i64 {x3_off}\n  %new_size_{n} = load i64, ptr %x3_p_{n}, align 8\n  \
                     store volatile i64 %new_size_{n}, ptr inttoptr (i64 262192 to ptr), align \
                     8\n  %dbgcr_{n} = load volatile i64, ptr inttoptr (i64 262200 to ptr), align \
                     8\n  %dbgcrp_{n} = add i64 %dbgcr_{n}, 1\n  store volatile i64 %dbgcrp_{n}, \
                     ptr inttoptr (i64 262200 to ptr), align 8\n  %new_size_a_{n} = add i64 \
                     %new_size_{n}, 7\n  %new_size_aligned_{n} = and i64 %new_size_a_{n}, -8\n  \
                     %old_bump_{n} = load i32, ptr inttoptr (i64 262176 to ptr), align 4\n  \
                     %old_bump_i64_{n} = zext i32 %old_bump_{n} to i64\n  %new_bump_i64_{n} = add \
                     i64 %old_bump_i64_{n}, %new_size_aligned_{n}\n  %new_bump_{n} = trunc i64 \
                     %new_bump_i64_{n} to i32\n  store i32 %new_bump_{n}, ptr inttoptr (i64 \
                     262176 to ptr), align 4\n  %new_ptr_p_{n} = inttoptr i32 %old_bump_{n} to \
                     ptr\n  %cmp_{n} = icmp ult i64 %old_size_{n}, %new_size_{n}\n  \
                     %copy_size_{n} = select i1 %cmp_{n}, i64 %old_size_{n}, i64 %new_size_{n}\n  \
                     call void @llvm.memcpy.p0.p0.i64(ptr %new_ptr_p_{n}, ptr %old_ptr_p_{n}, i64 \
                     %copy_size_{n}, i1 false)\n  %ret_p_{n} = getelementptr inbounds i8, ptr \
                     %state, i64 {ret_off}\n  store i64 %old_bump_i64_{n}, ptr %ret_p_{n}, align \
                     8\n  ret ptr %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    x0_off = x0_off,
                    x1_off = arg1_off,
                    x3_off = arg3_off,
                    ret_off = ret_off,
                ));
            }
            // `LibcMemcpy` (`dest`, `src`, `n` -> `dest`): out-of-image libc memcpy/memmove;
            // emit `@llvm.memmove` (overlap-safe) instead of a no-op leaf stub.
            Some(SymFnClass::LibcMemcpy) => {
                branch_stubs.push_str(&format!(
                    "; libc memcpy/memmove body for {sym} (X0=dst, X1=src, X2=n)\ndefine \
                     linkonce_odr ptr @{sym}(ptr %state, i64 %pc, ptr %memory) alwaysinline {{\n  \
                     %dst_p_{n} = getelementptr inbounds i8, ptr %state, i64 {x0_off}\n  \
                     %dst_i64_{n} = load i64, ptr %dst_p_{n}, align 8\n  %dst_i32_{n} = trunc i64 \
                     %dst_i64_{n} to i32\n  %dst_{n} = inttoptr i32 %dst_i32_{n} to ptr\n  \
                     %src_p_{n} = getelementptr inbounds i8, ptr %state, i64 {x1_off}\n  \
                     %src_i64_{n} = load i64, ptr %src_p_{n}, align 8\n  %src_i32_{n} = trunc i64 \
                     %src_i64_{n} to i32\n  %src_{n} = inttoptr i32 %src_i32_{n} to ptr\n  \
                     %nbytes_p_{n} = getelementptr inbounds i8, ptr %state, i64 {x2_off}\n  \
                     %nbytes_{n} = load i64, ptr %nbytes_p_{n}, align 8\n  call void \
                     @llvm.memmove.p0.p0.i64(ptr %dst_{n}, ptr %src_{n}, i64 %nbytes_{n}, i1 \
                     false)\n  %ret_p_{n} = getelementptr inbounds i8, ptr %state, i64 \
                     {ret_off}\n  store i64 %dst_i64_{n}, ptr %ret_p_{n}, align 8\n  ret ptr \
                     %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    x0_off = x0_off,
                    x1_off = arg1_off,
                    x2_off = arg2_off,
                    ret_off = ret_off,
                ));
            }
            // `LibcMemset` (`dest`, `byte`, `n` -> `dest`): emit volatile `@llvm.memset` so
            // hashbrown's `0xFF` EMPTY control-byte initialization is never dropped or reordered
            // after subsequent inlined volatile probe loads.
            Some(SymFnClass::LibcMemset) => {
                branch_stubs.push_str(&format!(
                    "; libc memset body for {sym} (X0=dst, X1=byte, X2=n)\ndefine linkonce_odr \
                     ptr @{sym}(ptr %state, i64 %pc, ptr %memory) alwaysinline {{\n  %dst_p_{n} = \
                     getelementptr inbounds i8, ptr %state, i64 {x0_off}\n  %dst_i64_{n} = load \
                     i64, ptr %dst_p_{n}, align 8\n  %dst_i32_{n} = trunc i64 %dst_i64_{n} to \
                     i32\n  %dst_{n} = inttoptr i32 %dst_i32_{n} to ptr\n  %byte_p_{n} = \
                     getelementptr inbounds i8, ptr %state, i64 {x1_off}\n  %byte_i64_{n} = load \
                     i64, ptr %byte_p_{n}, align 8\n  %byte_i8_{n} = trunc i64 %byte_i64_{n} to \
                     i8\n  %nbytes_p_{n} = getelementptr inbounds i8, ptr %state, i64 {x2_off}\n  \
                     %nbytes_{n} = load i64, ptr %nbytes_p_{n}, align 8\n  call void \
                     @llvm.memset.p0.i64(ptr %dst_{n}, i8 %byte_i8_{n}, i64 %nbytes_{n}, i1 \
                     true)\n  %ret_p_{n} = getelementptr inbounds i8, ptr %state, i64 {ret_off}\n  \
                     store i64 %dst_i64_{n}, ptr %ret_p_{n}, align 8\n  ret ptr %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    x0_off = x0_off,
                    x1_off = arg1_off,
                    x2_off = arg2_off,
                    ret_off = ret_off,
                ));
            }
            // `LibcSnprintf`: handles exact `"%d\0"` format by formatting the non-negative `i32`
            // vararg into `buf`, NUL-terminating, and returning digit count; other formats return `0`.
            Some(SymFnClass::LibcSnprintf) => {
                // Arch-neutral `%d` formatter: `buf` in `ARG[0]`, `fmt`/`va0` in
                // `pcs::SNPRINTF_FMT`/`SNPRINTF_VA0` (`X4`/`X5` for aarch64 `__snprintf_chk`,
                // `R8`/`R9` for Win64 direct `snprintf`).
                branch_stubs.push_str(&format!(
                    "; libc snprintf \"%d\" body for {sym} (buf=ARG0, fmt=SNPRINTF_FMT, \
                     arg=SNPRINTF_VA0)\ndefine linkonce_odr ptr @{sym}(ptr %state, i64 %pc, ptr \
                     %memory) {{\n  %buf_p_{n} = getelementptr inbounds i8, ptr %state, i64 \
                     {x0_off}\n  %sret_p_{n} = getelementptr inbounds i8, ptr %state, i64 \
                     {ret_off}\n  %buf_i64_{n} = load i64, ptr %buf_p_{n}, align 8\n  \
                     %buf_i32_{n} = trunc i64 %buf_i64_{n} to i32\n  %fmt_p_{n} = getelementptr \
                     inbounds i8, ptr %state, i64 {x4_off}\n  %fmt_i64_{n} = load i64, ptr \
                     %fmt_p_{n}, align 8\n  %fmt_i32_{n} = trunc i64 %fmt_i64_{n} to i32\n  \
                     %f0a_{n} = inttoptr i32 %fmt_i32_{n} to ptr\n  %f0_{n} = load i8, ptr \
                     %f0a_{n}, align 1\n  %f1i_{n} = add i32 %fmt_i32_{n}, 1\n  %f1a_{n} = \
                     inttoptr i32 %f1i_{n} to ptr\n  %f1_{n} = load i8, ptr %f1a_{n}, align 1\n  \
                     %f2i_{n} = add i32 %fmt_i32_{n}, 2\n  %f2a_{n} = inttoptr i32 %f2i_{n} to \
                     ptr\n  %f2_{n} = load i8, ptr %f2a_{n}, align 1\n  %c0_{n} = icmp eq i8 \
                     %f0_{n}, 37\n  %c1_{n} = icmp eq i8 %f1_{n}, 100\n  %c2_{n} = icmp eq i8 \
                     %f2_{n}, 0\n  %c01_{n} = and i1 %c0_{n}, %c1_{n}\n  %cok_{n} = and i1 \
                     %c01_{n}, %c2_{n}\n  br i1 %cok_{n}, label %fmtok_{n}, label \
                     %stub_{n}\nstub_{n}:\n  store i64 0, ptr %sret_p_{n}, align 8\n  ret ptr \
                     %memory\nfmtok_{n}:\n  %arg_p_{n} = getelementptr inbounds i8, ptr %state, \
                     i64 {x5_off}\n  %arg_i64_{n} = load i64, ptr %arg_p_{n}, align 8\n  %arg_{n} \
                     = trunc i64 %arg_i64_{n} to i32\n  %isz_{n} = icmp eq i32 %arg_{n}, 0\n  br \
                     i1 %isz_{n}, label %zero_{n}, label %count_{n}\nzero_{n}:\n  %zbuf_{n} = \
                     inttoptr i32 %buf_i32_{n} to ptr\n  store i8 48, ptr %zbuf_{n}, align 1\n  \
                     %znti_{n} = add i32 %buf_i32_{n}, 1\n  %znta_{n} = inttoptr i32 %znti_{n} to \
                     ptr\n  store i8 0, ptr %znta_{n}, align 1\n  store i64 1, ptr %sret_p_{n}, \
                     align 8\n  ret ptr %memory\ncount_{n}:\n  %cv_{n} = phi i32 [ %arg_{n}, \
                     %fmtok_{n} ], [ %cvn_{n}, %count_{n} ]\n  %cd_{n} = phi i32 [ 0, %fmtok_{n} \
                     ], [ %cdn_{n}, %count_{n} ]\n  %cvn_{n} = udiv i32 %cv_{n}, 10\n  %cdn_{n} = \
                     add i32 %cd_{n}, 1\n  %cdone_{n} = icmp eq i32 %cvn_{n}, 0\n  br i1 \
                     %cdone_{n}, label %wr_{n}, label %count_{n}\nwr_{n}:\n  %wv_{n} = phi i32 [ \
                     %arg_{n}, %count_{n} ], [ %wvn_{n}, %wr_{n} ]\n  %wi_{n} = phi i32 [ \
                     %cdn_{n}, %count_{n} ], [ %win_{n}, %wr_{n} ]\n  %wvn_{n} = udiv i32 \
                     %wv_{n}, 10\n  %wrem_{n} = urem i32 %wv_{n}, 10\n  %wdig_{n} = add i32 \
                     %wrem_{n}, 48\n  %wdig8_{n} = trunc i32 %wdig_{n} to i8\n  %win_{n} = sub \
                     i32 %wi_{n}, 1\n  %wai_{n} = add i32 %buf_i32_{n}, %win_{n}\n  %wa_{n} = \
                     inttoptr i32 %wai_{n} to ptr\n  store i8 %wdig8_{n}, ptr %wa_{n}, align 1\n  \
                     %wdone_{n} = icmp eq i32 %win_{n}, 0\n  br i1 %wdone_{n}, label %fin_{n}, \
                     label %wr_{n}\nfin_{n}:\n  %nti_{n} = add i32 %buf_i32_{n}, %cdn_{n}\n  \
                     %nta_{n} = inttoptr i32 %nti_{n} to ptr\n  store i8 0, ptr %nta_{n}, align \
                     1\n  %len64_{n} = zext i32 %cdn_{n} to i64\n  store i64 %len64_{n}, ptr \
                     %sret_p_{n}, align 8\n  ret ptr %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    x0_off = x0_off,
                    ret_off = ret_off,
                    // fmt/vararg slots are shape-specific per arch —
                    // __snprintf_chk's X4/X5 on aarch64, direct
                    // snprintf's R8/R9 on Windows x64 (see pcs).
                    x4_off = pcs::SNPRINTF_FMT,
                    x5_off = pcs::SNPRINTF_VA0,
                ));
            }
            // `BumpDealloc`: no-op under bump allocation; returns memory token unchanged.
            Some(SymFnClass::BumpDealloc) => {
                branch_stubs.push_str(&format!(
                    "; bump-dealloc body for {sym} — noop (bump+leak)\ndefine linkonce_odr ptr \
                     @{sym}(ptr %state, i64 %pc, ptr %memory) alwaysinline {{\n  ret ptr \
                     %memory\n}}\n",
                    sym = ext.sym_name,
                ));
            }
            Some(SymFnClass::CallIndirect) => {
                // `CallIndirect(table_idx, refany_lo, refany_hi, info_ptr) -> i32`: lowers
                // `inttoptr` to wasm `call_indirect` over `__indirect_function_table`, with a
                // volatile store to `@__az_call_observer` to prevent DCE.
                branch_stubs.push_str(&format!(
                    "; __az_call_indirect bridge — lowers to wasm call_indirect\ndefine \
                     linkonce_odr ptr @{sym}(ptr %state, i64 %pc, ptr %memory) alwaysinline {{\n  \
                     %tidx_p_{n} = getelementptr inbounds i8, ptr %state, i64 {x0_off}\n  \
                     %tidx_64_{n} = load i64, ptr %tidx_p_{n}, align 8\n  %tidx_{n} = trunc i64 \
                     %tidx_64_{n} to i32\n  %lo_p_{n} = getelementptr inbounds i8, ptr %state, \
                     i64 {x1_off}\n  %lo_{n} = load i64, ptr %lo_p_{n}, align 8\n  %hi_p_{n} = \
                     getelementptr inbounds i8, ptr %state, i64 {x2_off}\n  %hi_{n} = load i64, \
                     ptr %hi_p_{n}, align 8\n  %info_p_{n} = getelementptr inbounds i8, ptr \
                     %state, i64 {x3_off}\n  %info_64_{n} = load i64, ptr %info_p_{n}, align 8\n  \
                     %info_{n} = trunc i64 %info_64_{n} to i32\n  %fn_{n} = inttoptr i32 \
                     %tidx_{n} to ptr\n  %r_{n} = call i32 %fn_{n}(i64 %lo_{n}, i64 %hi_{n}, i32 \
                     %info_{n})\n  store volatile i32 %r_{n}, ptr @__az_call_observer, align 4\n  \
                     %r_64_{n} = zext i32 %r_{n} to i64\n  %ret_p_{n} = getelementptr inbounds \
                     i8, ptr %state, i64 {ret_off}\n  store i64 %r_64_{n}, ptr %ret_p_{n}, align \
                     8\n  ret ptr %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    x0_off = x0_off,
                    x1_off = arg1_off,
                    x2_off = arg2_off,
                    x3_off = arg3_off,
                    ret_off = ret_off,
                ));
            }
            Some(SymFnClass::CallIndirectLayout4) => {
                // `CallIndirectLayout4(table_idx, refany_lo, refany_hi, info_ptr, out_ptr) -> i32`:
                // 4-arg layout callback variant appending `out_ptr` for sret `AzDom` writes.
                branch_stubs.push_str(
                    &format!(
                        "; __az_call_indirect_layout4 bridge — wasm call_indirect for layout cb \
                         (M9-3)\ndefine linkonce_odr ptr @{sym}(ptr %state, i64 %pc, ptr %memory) \
                         alwaysinline {{\n  %tidx_p_{n} = getelementptr inbounds i8, ptr %state, \
                         i64 {x0_off}\n  %tidx_64_{n} = load i64, ptr %tidx_p_{n}, align 8\n  \
                         %tidx_{n} = trunc i64 %tidx_64_{n} to i32\n  %lo_p_{n} = getelementptr \
                         inbounds i8, ptr %state, i64 {x1_off}\n  %lo_{n} = load i64, ptr \
                         %lo_p_{n}, align 8\n  %hi_p_{n} = getelementptr inbounds i8, ptr %state, \
                         i64 {x2_off}\n  %hi_{n} = load i64, ptr %hi_p_{n}, align 8\n  \
                         %info_p_{n} = getelementptr inbounds i8, ptr %state, i64 {x3_off}\n  \
                         %info_64_{n} = load i64, ptr %info_p_{n}, align 8\n  %info_{n} = trunc \
                         i64 %info_64_{n} to i32\n  {out_load}                       %fn_{n} = \
                         inttoptr i32 %tidx_{n} to ptr\n  %r_{n} = call i32 %fn_{n}(i64 %lo_{n}, \
                         i64 %hi_{n}, i32 %info_{n}, i32 %out_{n})\n  store volatile i32 %r_{n}, \
                         ptr @__az_call_observer, align 4\n  %r_64_{n} = zext i32 %r_{n} to i64\n  \
                         %ret_p_{n} = getelementptr inbounds i8, ptr %state, i64 {ret_off}\n  \
                         store i64 %r_64_{n}, ptr %ret_p_{n}, align 8\n  ret ptr %memory\n}}\n",
                        sym = ext.sym_name,
                        n = n_suffix,
                        x0_off = x0_off,
                        x1_off = arg1_off,
                        x2_off = arg2_off,
                        x3_off = arg3_off,
                        ret_off = ret_off,
                        // 5th arg (`out_ptr`): `X4` on aarch64, guest stack `[SP_entry + 40]` on Win64.
                        out_load = if cfg!(target_arch = "x86_64") {
                            format!(
                                "                       %sp_p_{n} = getelementptr inbounds i8, \
                                 ptr %state, i64 {sp}\n  %sp_64_{n} = load i64, ptr %sp_p_{n}, \
                                 align 8\n  %sp_32_{n} = trunc i64 %sp_64_{n} to i32\n  \
                                 %outaddr_{n} = add i32 %sp_32_{n}, 40\n  %outpp_{n} = inttoptr \
                                 i32 %outaddr_{n} to ptr\n  %out_64_{n} = load i64, ptr \
                                 %outpp_{n}, align 8\n  %out_{n} = trunc i64 %out_64_{n} to i32\n \
                                  ",
                                n = n_suffix,
                                sp = pcs::SP,
                            )
                        } else {
                            format!(
                                "                       %out_p_{n} = getelementptr inbounds i8, \
                                 ptr %state, i64 {x4}\n  %out_64_{n} = load i64, ptr %out_p_{n}, \
                                 align 8\n  %out_{n} = trunc i64 %out_64_{n} to i32\n  ",
                                n = n_suffix,
                                x4 = 608u64, // X4
                            )
                        },
                    ),
                );
            }
            Some(SymFnClass::ResolveCallback) => {
                // `ResolveCallback`: calls imported `@__az_resolve_callback(ARG[0]) -> i32` and
                // writes the result to `RET` plus a volatile `@__az_call_observer` sink to defeat DCE.
                branch_stubs.push_str(&format!(
                    "; __az_resolve_callback bridge → JS-imported\ndefine linkonce_odr ptr \
                     @{sym}(ptr %state, i64 %pc, ptr %memory) alwaysinline {{\n  %addr_p_{n} = \
                     getelementptr inbounds i8, ptr %state, i64 {x0_off}\n  %addr_{n} = load i64, \
                     ptr %addr_p_{n}, align 8\n  %r_{n} = call i32 @__az_resolve_callback(i64 \
                     %addr_{n})\n  store volatile i32 %r_{n}, ptr @__az_call_observer, align 4\n  \
                     %r_64_{n} = zext i32 %r_{n} to i64\n  %ret_p_{n} = getelementptr inbounds \
                     i8, ptr %state, i64 {ret_off}\n  store i64 %r_64_{n}, ptr %ret_p_{n}, align \
                     8\n  ret ptr %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    x0_off = x0_off,
                    ret_off = ret_off,
                ));
            }
            Some(SymFnClass::HostRequest) => {
                // `HostRequest`: hands `(id, msg_ptr, msg_len)` from `ARG[0..3]` to the imported
                // `@__az_host_request` (the web host answers later through `AzRequest_hostAnswer`);
                // returns nothing, so `RET` is left as it is.
                branch_stubs.push_str(&format!(
                    "; __az_host_post bridge → JS-imported __az_host_request\ndefine linkonce_odr ptr \
                     @{sym}(ptr %state, i64 %pc, ptr %memory) alwaysinline {{\n  %id_p_{n} = \
                     getelementptr inbounds i8, ptr %state, i64 {x0_off}\n  %id_{n} = load i64, \
                     ptr %id_p_{n}, align 8\n  %msg_p_{n} = getelementptr inbounds i8, ptr %state, \
                     i64 {x1_off}\n  %msg_{n} = load i64, ptr %msg_p_{n}, align 8\n  %len_p_{n} = \
                     getelementptr inbounds i8, ptr %state, i64 {x2_off}\n  %len_{n} = load i64, \
                     ptr %len_p_{n}, align 8\n  call void @__az_host_request(i64 %id_{n}, i64 \
                     %msg_{n}, i64 %len_{n})\n  store volatile i32 1, ptr @__az_call_observer, align \
                     4\n  ret ptr %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    x0_off = x0_off,
                    x1_off = arg1_off,
                    x2_off = arg2_off,
                ));
            }
            // `Leaf`: emit a no-op returning memory unchanged and zeroing `RET` (`X0`/`RAX`)
            // so callers do not interpret a staged input pointer as a non-zero length or pointer.
            Some(SymFnClass::Leaf) => {
                branch_stubs.push_str(&format!(
                    "; Leaf body for {sym} — noop with the scalar-return slot zeroed (avoids \
                     garbage-return traps)\ndefine linkonce_odr ptr @{sym}(ptr %state, i64 %pc, \
                     ptr %memory) alwaysinline {{\n  %leaf_x0_p_{n} = getelementptr inbounds i8, \
                     ptr %state, i64 {x0_off}\n  store i64 0, ptr %leaf_x0_p_{n}, align 8\n  ret \
                     ptr %memory\n}}\n",
                    sym = ext.sym_name,
                    n = n_suffix,
                    // Zero the return slot (`X0` / `RAX`) rather than `ARG[0]`.
                    x0_off = ret_off,
                ));
            }
            // NeverLift: AzApp_run + other server-entry-points. Should
            // never appear in a cb body; emit a trap so we hear about
            // it loudly if it ever fires through.
            Some(SymFnClass::NeverLift) => {
                // Record the reached `NeverLift` synth address at `0x40048` before trapping.
                let nl_marker = ext
                    .sym_name
                    .strip_prefix("sub_")
                    .and_then(|h| u64::from_str_radix(h, 16).ok())
                    .unwrap_or(0xDEAD);
                branch_stubs.push_str(&format!(
                    "; NeverLift trap for {sym}\ndefine linkonce_odr ptr @{sym}(ptr %state, i64 \
                     %pc, ptr %memory) {{\n  store volatile i64 {marker}, ptr inttoptr (i64 \
                     262216 to ptr), align 8\n  unreachable\n}}\n",
                    sym = ext.sym_name,
                    marker = nl_marker,
                ));
            }
            // Unclassified address: leave as `env.sub_<hex>` import unless it falls near
            // `lift_addr + REC_MARKER`, in which case emit a recursive forwarder to `sub_<lift_addr>`.
            None => {
                // ext.sym_name is `sub_<hex>`. Parse the address.
                let parsed_addr = ext
                    .sym_name
                    .strip_prefix("sub_")
                    .and_then(|h| u64::from_str_radix(h, 16).ok());
                let is_recursive_marker = parsed_addr.map_or(false, |a| {
                    // Match each arch's recursive-call bias (`+0x4000000` on aarch64,
                    // `+0x10000000` on x86-64) so self-recursive targets forward to `sub_<lift_addr>`.
                    #[cfg(target_arch = "aarch64")]
                    const REC_MARKER: u64 = 0x0400_0000;
                    #[cfg(target_arch = "x86_64")]
                    const REC_MARKER: u64 = 0x1000_0000;
                    let delta = a.wrapping_sub(REC_MARKER);
                    delta >= lift_addr && delta < lift_addr.saturating_add(0x0100_0000)
                });
                if is_recursive_marker {
                    // On x86-64, pass entry `lift_addr` as callee `%pc` so `%pc`-relative jump-table
                    // loads resolve and do not accumulate `+0x1000_0000` across recursive frames;
                    // aarch64 passes `%pc` through unchanged for PC-dispatch.
                    let rec_pc_arg = if cfg!(target_arch = "x86_64") {
                        format!("i64 {}", lift_addr)
                    } else {
                        "i64 %pc".to_string()
                    };
                    branch_stubs.push_str(&format!(
                        "; recursive-bl forwarder for {sym} (rewriter sentinel; pc→entry on \
                         x86)\ndefine linkonce_odr ptr @{sym}(ptr %state, i64 %pc, ptr %memory) \
                         alwaysinline {{\n  %r_{n} = tail call ptr @sub_{lift_hex}(ptr %state, \
                         {rec_pc_arg}, ptr %memory)\n  ret ptr %r_{n}\n}}\n",
                        sym = ext.sym_name,
                        n = n_suffix,
                        lift_hex = format!("{:x}", lift_addr),
                        rec_pc_arg = rec_pc_arg,
                    ));
                    eprintln!(
                        "[azul-web]   recursive-bl forwarder: {} → sub_{:x}",
                        ext.sym_name, lift_addr,
                    );
                } else {
                    // Unresolvable out-of-image target: record address at `0x40048` and trap instead of stubbing.
                    let marker = parsed_addr.unwrap_or(0xDEAD);
                    branch_stubs.push_str(&format!(
                        "; unresolvable-extern trap for {sym}
                         define linkonce_odr ptr @{sym}(ptr %state, i64 %pc, ptr %memory) {{
                             store volatile i64 {marker}, ptr inttoptr (i64 262216 to ptr), align 8
                             unreachable
                         }}
",
                        sym = ext.sym_name,
                        marker = marker,
                    ));
                    eprintln!(
                        "[azul-web]   unclassified extern: {} — emitting TRAP body (was: env \
                         import)",
                        ext.sym_name
                    );
                }
            }
        }
    }
    // On x86-64, synthetic `alwaysinline` helper bodies model calls without a `ret` instruction
    // (`RSP += 8`), so `inject_helper_ret_pop` balances the pushed return address directly
    // (aarch64 `bl`/`ret` uses `X30` and does not touch SP).
    #[cfg(target_arch = "x86_64")]
    {
        branch_stubs = inject_helper_ret_pop(&branch_stubs);
    }
    // `#1` marks the JS import with `memory(readwrite, inaccessiblemem: readwrite)` so LLVM 21+
    // does not treat the external import as `memory(none)` and DCE the call chain; `llvm-link`
    // and `Linker::linkInModule` renumber local attribute groups on merge.
    let import_attrs = "attributes #1 = { nounwind memory(readwrite, inaccessiblemem: readwrite) \
                        \"wasm-import-module\"=\"env\" \
                        \"wasm-import-name\"=\"__az_resolve_callback\" }\n\
                        attributes #2 = { nounwind memory(readwrite, inaccessiblemem: readwrite) \
                        \"wasm-import-module\"=\"env\" \
                        \"wasm-import-name\"=\"__az_host_request\" }\n";
    // `@__az_call_observer` is a volatile anti-DCE sink for bridge stubs; `@__az_resolve_callback`
    // is declared once here so multiple bridge sites do not duplicate it. The shared bump pointer
    // lives at fixed linear address `0x40020` (see `emit_bump_helpers_object`), above the
    // 64 KiB wasm stack and `[0..96 MiB)` image bands.
    let bump_global = "@__az_call_observer = linkonce_odr global i32 0, align 4\ndeclare i32 \
                       @__az_resolve_callback(i64) #1\ndeclare void @__az_host_request(i64, i64, \
                       i64) #2\n";
    let _ = export_as; // used inside the format string via the named arg below
    format!(
        r#"; M6 helper module — see `dll/src/web/transpiler_remill.rs::emit_helper_ir`.
target datalayout = "e-m:e-i8:8:32-i16:16:32-i64:64-i128:128-n32:64-S128"
target triple = "aarch64-apple-macosx-macho"

%struct.State = type opaque

define linkonce_odr ptr @__remill_function_return(ptr %state, i64 %pc, ptr %memory) alwaysinline {{
  ret ptr %memory
}}
define linkonce_odr ptr @__remill_function_call(ptr %state, i64 %pc, ptr %memory) alwaysinline {{
  ; M12.7 validation: this is a NO-OP today (the indirect-call target is never
  ; executed → garbage return/side-effects). Count silent indirect calls @0x4014C
  ; (262476) + ring the 16 most-recent TARGET PCs @0x401A0 (262560)+i*4, so the
  ; probe can confirm/quantify how many indirect calls the layout silently drops.
  %fcp = trunc i64 %pc to i32
  %fcc = call i32 @__remill_read_memory_32(ptr %memory, i64 262476)
  %fcc1 = add i32 %fcc, 1
  %fcm = call ptr @__remill_write_memory_32(ptr %memory, i64 262476, i32 %fcc1)
  %fcidx = and i32 %fcc, 15
  %fcoff = mul i32 %fcidx, 4
  %fcea = add i32 %fcoff, 262560
  %fcea64 = zext i32 %fcea to i64
  %fcm2 = call ptr @__remill_write_memory_32(ptr %fcm, i64 %fcea64, i32 %fcp)
  ; M12.7 FIX: dispatch the indirect call to the target dep (was a silent no-op).
  %fcr = call ptr @__az_indirect_dispatch(ptr %state, i64 %pc, ptr %fcm2)
  ret ptr %fcr
}}
define linkonce_odr ptr @__remill_jump(ptr %state, i64 %pc, ptr %memory) alwaysinline {{
  ; [FIX] Dispatch the indirect JUMP — this was `ret ptr %memory`,
  ; i.e. a SILENT no-op, and it swallowed every register-indirect TAIL-CALL.
  ; Rust at -O lowers dyn-trait tail positions to exactly that shape:
  ;   mov rdx,[rdx+8]      ; Formatter.buf.vtable
  ;   mov r8,[rdx+0x20]    ; the write_char slot (translated to a SYNTH entry
  ;                        ;  by the data-pointer rewrite)
  ;   jmp r8
  ; With the no-op, the wrapper skipped the entire tail callee and returned
  ; with garbage AL — observed as `<char as Display>::fmt` "returning" the
  ; char itself, so core::fmt::write saw Err and format_inner's .expect blew
  ; up: EVERY `format!` with a formatted argument failed, silently (no trap,
  ; no unk count). Route to the dispatcher exactly like __remill_function_call
  ; above (its "M12.7 FIX" line): entry-PC targets hit their case and run; a
  ; genuinely unknown PC falls to `unk`, which counts at 0x40158 and records
  ; the PC at 0x40900 — visible instead of silent. A jump is a continuation
  ; (no return address involved), so returning the callee's memory token here
  ; and letting the caller's own `ret` propagate is exactly the tail-call
  ; semantics; the callee's RAX is already in State.
  %jr = call ptr @__az_indirect_dispatch(ptr %state, i64 %pc, ptr %memory)
  ret ptr %jr
}}
define linkonce_odr ptr @__remill_missing_block(ptr %state, i64 %pc, ptr %memory) alwaysinline {{
  ; NOTE: must RETURN (not trap) — the cascade/hydration path has hot missing_blocks
  ; that return-and-continue. M12.7 diag (non-trapping): record LAST missing_block PC
  ; @0x400F8 (262392) + count @0x400FC (262396), then ret. Cascade-safe.
  %mbp = trunc i64 %pc to i32
  %mbm1 = call ptr @__remill_write_memory_32(ptr %memory, i64 262392, i32 %mbp)
  %mbc = call i32 @__remill_read_memory_32(ptr %mbm1, i64 262396)
  %mbc1 = add i32 %mbc, 1
  %mbm2 = call ptr @__remill_write_memory_32(ptr %mbm1, i64 262396, i32 %mbc1)
  ; M12.7: also record each missing-block TARGET PC into a 16-slot ring
  ; @0x40160 (262496)+i*4 (i = count & 15), so the probe can otool ALL sites.
  %mbidx = and i32 %mbc, 15
  %mboff = mul i32 %mbidx, 4
  %mbea = add i32 %mboff, 262496
  %mbea64 = zext i32 %mbea to i64
  %mbm3 = call ptr @__remill_write_memory_32(ptr %mbm2, i64 %mbea64, i32 %mbp)
  ; M12.7 FIX: dispatch the unresolved indirect branch (br tail-call) to the
  ; target dep (was returning garbage %memory). Resolved targets run; unknown
  ; targets fall through to the dispatcher's no-op default.
  %mbr = call ptr @__az_indirect_dispatch(ptr %state, i64 %pc, ptr %mbm3)
  ret ptr %mbr
}}
define linkonce_odr ptr @__remill_error(ptr %state, i64 %pc, ptr %memory) alwaysinline {{
  ; NOTE: returns (not traps). M12.7 diag (non-trapping): record LAST __remill_error PC
  ; @0x400F0 (262384) + count @0x400F4 (262388), then ret. The PC is the SYNTH addr of the
  ; unlifted instruction (otool libazul @ native = pc - 0x110000 + image1_native_base).
  %erp = trunc i64 %pc to i32
  %erm1 = call ptr @__remill_write_memory_32(ptr %memory, i64 262384, i32 %erp)
  %erc = call i32 @__remill_read_memory_32(ptr %erm1, i64 262388)
  %erc1 = add i32 %erc, 1
  %erm2 = call ptr @__remill_write_memory_32(ptr %erm1, i64 262388, i32 %erc1)
  ; Also record each unlifted-instr PC into a 16-slot ring @0x401A0
  ; (262560)+i*4 (i = count & 15), mirroring the missing_block ring @0x40160, so
  ; the gate can otool ALL unlifted-instruction sites (not just the last) in one pass.
  %eridx = and i32 %erc, 15
  %eroff = mul i32 %eridx, 4
  %erea = add i32 %eroff, 262560
  %erea64 = zext i32 %erea to i64
  %erm3 = call ptr @__remill_write_memory_32(ptr %erm2, i64 %erea64, i32 %erp)
  ret ptr %erm3
}}
; M12.7 indirect-call dispatch: WEAK + NOINLINE no-op default. The batched transitive lift
; emits a STRONG `@__az_indirect_dispatch` (a `switch i64 %pc → call @sub_<csynth>`
; over every lifted dep) into a dispatcher .o that OVERRIDES this weak def, so
; indirect calls (blr) / tail-call jumps (br) reach their real target instead of
; silently no-op'ing. Non-batched paths (single-cb wasms with no dispatcher .o)
; keep this no-op fallback (their indirect calls are rare and were already no-ops).
define weak ptr @__az_indirect_dispatch(ptr %state, i64 %pc, ptr %memory) noinline optnone {{
  ; M12.7 diag: count weak-default hits @0x4015C (262492). If this is >0 the strong
  ; dispatcher .o did NOT override this weak def (indirect calls stayed no-op).
  %wdc = call i32 @__remill_read_memory_32(ptr %memory, i64 262492)
  %wdc1 = add i32 %wdc, 1
  %wdm = call ptr @__remill_write_memory_32(ptr %memory, i64 262492, i32 %wdc1)
  ret ptr %wdm
}}
; M10-B1.a alias-scope metadata for guest memory ops.
;
; Every `__remill_*memory_*` load/store goes through `inttoptr i64
; %addr to ptr`, which defeats LLVM's standard alias analysis — the
; resulting pointer's provenance is unknown, so AA conservatively
; assumes it might alias the wrapper's State alloca. That defeats
; SROA on the State alloca and keeps a 1088-byte stack buffer alive
; per call (plus all the GEPs into it).
;
; Tagging the inttoptr loads/stores with `!alias.scope !az_guest_list`
; + `!noalias !az_host_list`, combined with a parallel pass on the
; lifted IR that tags every State / local-alloca access with the
; mirror metadata, lets AA prove guest ≠ host. SROA promotes the
; State alloca to register-resident scalars.
;
; Scope identity across helper + lifted IR uses STRING-NAMED scopes
; — llvm-link merges metadata nodes by content, so two structurally
; identical scope/domain nodes from helper and lifted IR collapse to
; one set after link. See `tag_state_accesses` for the mirror side.
define linkonce_odr i8 @__remill_read_memory_8(ptr %memory, i64 %addr) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  %v = load volatile i8, ptr %p, align 1, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret i8 %v
}}
define linkonce_odr i16 @__remill_read_memory_16(ptr %memory, i64 %addr) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  %v = load volatile i16, ptr %p, align 2, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret i16 %v
}}
define linkonce_odr i32 @__remill_read_memory_32(ptr %memory, i64 %addr) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  %v = load volatile i32, ptr %p, align 4, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret i32 %v
}}
define linkonce_odr i64 @__remill_read_memory_64(ptr %memory, i64 %addr) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  %v = load volatile i64, ptr %p, align 8, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret i64 %v
}}
; M12.7: FP loads (`ldr s/d/q`) lift to __remill_read_memory_f32/f64. Without
; these definitions they're unresolved imports stubbed to 0 at runtime — which
; silently corrupts any FP-register-loaded INTEGER data. hashbrown's NEON
; control-group scan (RawIterRange / match) loads the 8-byte control group via
; `ldr d` → reads 0 → every byte looks FULL (top-bit 0) → the iterator never
; terminates (the layout solver's infinite loop). The value only round-trips
; through memory to a SIMD reg (no FP arithmetic), so a plain typed load
; preserves the exact bits — no NaN canonicalization.
define linkonce_odr float @__remill_read_memory_f32(ptr %memory, i64 %addr) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  %v = load volatile float, ptr %p, align 4, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret float %v
}}
define linkonce_odr double @__remill_read_memory_f64(ptr %memory, i64 %addr) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  %v = load volatile double, ptr %p, align 8, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret double %v
}}
define linkonce_odr ptr @__remill_write_memory_f32(ptr %memory, i64 %addr, float %val) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  store volatile float %val, ptr %p, align 4, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret ptr %memory
}}
define linkonce_odr ptr @__remill_write_memory_f64(ptr %memory, i64 %addr, double %val) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  store volatile double %val, ptr %p, align 8, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret ptr %memory
}}
define linkonce_odr ptr @__remill_write_memory_8(ptr %memory, i64 %addr, i8 %val) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  store volatile i8 %val, ptr %p, align 1, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret ptr %memory
}}
define linkonce_odr ptr @__remill_write_memory_16(ptr %memory, i64 %addr, i16 %val) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  store volatile i16 %val, ptr %p, align 2, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret ptr %memory
}}
define linkonce_odr ptr @__remill_write_memory_32(ptr %memory, i64 %addr, i32 %val) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  store volatile i32 %val, ptr %p, align 4, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret ptr %memory
}}
define linkonce_odr ptr @__remill_write_memory_64(ptr %memory, i64 %addr, i64 %val) alwaysinline {{
  %p = inttoptr i64 %addr to ptr
  store volatile i64 %val, ptr %p, align 8, !alias.scope !{az_guest_list}, !noalias !{az_host_list}
  ret ptr %memory
}}
define linkonce_odr ptr @__remill_barrier_load_load(ptr %memory) alwaysinline {{ ret ptr %memory }}
define linkonce_odr ptr @__remill_barrier_load_store(ptr %memory) alwaysinline {{ ret ptr %memory }}
define linkonce_odr ptr @__remill_barrier_store_load(ptr %memory) alwaysinline {{ ret ptr %memory }}
define linkonce_odr ptr @__remill_barrier_store_store(ptr %memory) alwaysinline {{ ret ptr %memory }}
; sync_hyper_call (svc/hvc/smc style instructions). Noop pass-through.
define linkonce_odr ptr @__remill_sync_hyper_call(ptr %state, ptr %memory, i32 %call_num) alwaysinline {{ ret ptr %memory }}

; Flag-computation intrinsics. remill emits these to compute the
; result of arithmetic flag effects (zero/sign/carry/overflow); the
; first arg is the result the lift's high-level operator already
; computed. Noop body: return %r unchanged. Variadic-correct: the
; remaining args (the inputs that produced %r) are ignored at this
; level because the lift's high-level arithmetic was lowered with
; native i32/i64 ops that already set the right value in %r.
define linkonce_odr i1 @__remill_flag_computation_sign(i1 %r, ...) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_flag_computation_zero(i1 %r, ...) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_flag_computation_carry(i1 %r, ...) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_flag_computation_overflow(i1 %r, ...) alwaysinline {{ ret i1 %r }}

; Compare-predicate intrinsics. The single arg IS the predicate
; result; the intrinsic is structurally a no-op identity. Same
; rationale as the flag-computation ones.
define linkonce_odr i1 @__remill_compare_eq(i1 %r) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_compare_neq(i1 %r) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_compare_slt(i1 %r) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_compare_sle(i1 %r) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_compare_sgt(i1 %r) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_compare_sge(i1 %r) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_compare_ult(i1 %r) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_compare_ule(i1 %r) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_compare_ugt(i1 %r) alwaysinline {{ ret i1 %r }}
define linkonce_odr i1 @__remill_compare_uge(i1 %r) alwaysinline {{ ret i1 %r }}

; Bump-allocator shared heap pointer (M8.4c). linkonce_odr so
; wasm-ld dedupes across all azul-mini objects + any per-callback
; module emitting the same helper. Initial offset 65536 (64 KiB)
; leaves the wasm stack guard zone alone.
{bump_global}

; JS-imported symbols: attributes block (M8.5a). Marks
; @__az_resolve_callback as a wasm import from `env`.
{import_attrs}
; M7 branch-destination bodies — see `parse_extern_sub_declares` +
; `branch_target_to_host_addr`. Each `sub_<hex>` corresponds to a
; `bl` instruction in the lifted body whose target falls outside
; the byte map remill saw. dladdr-resolved symbols matching
; `__rust_alloc` get a bump-allocator body (M8.4c); everything else
; gets a noop body (M7 / M8.9 will replace specific framework calls
; with imports from azul-mini).
{branch_stubs}

declare ptr @sub_{lift_addr_hex}(ptr noalias, i64, ptr noalias)
declare void @llvm.memset.p0.i64(ptr nocapture writeonly, i8, i64, i1 immarg)
declare void @llvm.memcpy.p0.p0.i64(ptr nocapture writeonly, ptr nocapture readonly, i64, i1 immarg)
declare void @llvm.memmove.p0.p0.i64(ptr nocapture writeonly, ptr nocapture readonly, i64, i1 immarg)

; Callback kind: {kind}. Wrapper synthesized from
; the matching `CallbackSignature`. PCS table at the top of
; `transpiler_remill.rs`. Exports as `{export_as}` so wasm-ld can
; surface it to the loader / JS.
define {ret_ty} @{export_as}({params}) {{
  ; M12.8: stack_buf MUST come first (higher addr) so that lifted
  ; AArch64 `stp/str ..., [sp, #+N]` writes (positive offsets)
  ; land in the caller's wasm-stack space — not in %state_buf.
  ; Wasm-stack grows down, so the SECOND alloca is at a LOWER
  ; address. If state_buf were first, writes at SP+N (N<1088)
  ; would land in state_buf and corrupt State.SP at offset 1040,
  ; triggering downstream traps when later code re-reads SP.
  ;
  ; Stack scratch: SP-relative spills land here. Its address IS
  ; ptrtoint'd (for the initial SP value), so SROA can't promote
  ; this one — but it's small and self-contained.
  %stack_buf = alloca [{stack_size} x i8], align 16
  ; State: register-file storage. Strictly aliased (no `ptrtoint`
  ; ever taken of `%state_buf`), so opt -O2's SROA can promote it
  ; into individual scalar slots after the lifted body inlines.
  %state_buf = alloca [{state_size} x i8], align 16

  call void @llvm.memset.p0.i64(ptr %state_buf, i8 0, i64 {state_size}, i1 false)

  ; SP register holds the initial guest stack pointer as an i64: the
  ; top of %stack_buf on aarch64, SP_HEADROOM below the top on
  ; Windows x64 (the fake return-address slot, the 32-byte shadow
  ; space, guest-stack args and ByValCopyPtr aggregate copies live
  ; ABOVE SP there). The lifted body decrements toward lower
  ; addresses within the stack buffer; loads/stores via inttoptr
  ; land in-bounds. This is the ONLY ptrtoint in the wrapper — and
  ; it's of %stack_buf, not %state_buf, so %state_buf stays
  ; SROA-eligible. Defined BEFORE the arg prologue so StackArg /
  ; ByValCopyPtr stores can reference %sp_int.
  %sp_top = getelementptr inbounds i8, ptr %stack_buf, i64 {sp_init_off}
  %sp_int = ptrtoint ptr %sp_top to i64
  %sp_slot = getelementptr inbounds i8, ptr %state_buf, i64 {sp_off}
  store i64 %sp_int, ptr %sp_slot, align 8
{retaddr_zero}{prologue}
  ; Memory token is null — every memory op was lowered to a real
  ; load/store above, so the token is dead inside the body.
  %_ret_mem = call ptr @sub_{lift_addr_hex}(ptr %state_buf, i64 {lift_addr_dec}, ptr null)

{ret_code}}}

; M10-B1.a alias-scope graph. Two disjoint scopes in one domain:
; "guest" wraps inttoptr-loaded linear-memory pointers,
; "host" wraps the wrapper's State alloca + lifted-IR local
; allocas. Cross-module identity by content: llvm-link uniques
; metadata nodes by structural hash, so the equivalent definitions
; emitted by `tag_state_accesses` in the lifted IR merge into the
; same scope nodes after link.
!{az_domain_id} = !{{!"az_alias_domain"}}
!{az_guest_scope_id} = !{{!"az_guest_scope", !{az_domain_id}}}
!{az_host_scope_id} = !{{!"az_host_scope", !{az_domain_id}}}
!{az_guest_list} = !{{!{az_guest_scope_id}}}
!{az_host_list} = !{{!{az_host_scope_id}}}
"#,
        kind = sig.kind,
        ret_ty = ret_ty,
        params = params,
        prologue = prologue.trim_end(),
        ret_code = ret_code,
        lift_addr_hex = format!("{:x}", lift_addr),
        lift_addr_dec = lift_addr,
        sp_off = sp_off,
        state_size = state_size,
        stack_size = stack_size,
        sp_init_off = sp_init_off,
        retaddr_zero = if cfg!(target_arch = "x86_64") {
            "  ; x86: zero the fake return-address slot at [SP] so the lifted\n  ; body's final \
             `ret` pops 0 (mirrors aarch64's zeroed X30/LR).\n  store i64 0, ptr %sp_top, align 8\n"
        } else {
            ""
        },
        branch_stubs = branch_stubs.trim_end(),
        bump_global = bump_global.trim_end(),
        import_attrs = import_attrs.trim_end(),
        export_as = export_as,
        az_domain_id = AZ_DOMAIN_MD_ID,
        az_guest_scope_id = AZ_GUEST_SCOPE_MD_ID,
        az_host_scope_id = AZ_HOST_SCOPE_MD_ID,
        az_guest_list = AZ_GUEST_LIST_MD_ID,
        az_host_list = AZ_HOST_LIST_MD_ID,
    )
}

/// Parse `declare ptr @sub_<hex>(...)` external declarations in lifted IR (excluding the
/// defined entry `sub_<lift_addr_hex>`), returning bare `"sub_<hex>"` names.
fn parse_extern_sub_declares(ir: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for line in ir.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("declare ptr @sub_") else {
            continue;
        };
        let Some(paren_idx) = rest.find('(') else {
            continue;
        };
        let hex_part = &rest[..paren_idx];
        if !hex_part.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let sym = format!("sub_{}", hex_part);
        if seen.insert(sym.clone()) {
            out.push(sym);
        }
    }
    out
}

/// Deduplicate `declare ptr @sub_<hex>(...)` lines and drop declarations that already have a
/// `define` in the same module (e.g. after canonical renaming or self-recursion `.2` stripping)
/// so `llvm-link`/`opt` do not reject redefinitions.
fn dedup_sub_declares(ir: &str) -> String {
    use std::collections::HashSet;
    // Pass 1: enumerate defined sub_<hex> names.
    let mut defined: HashSet<String> = HashSet::new();
    for line in ir.lines() {
        let trimmed = line.trim_start();
        // "define ... @sub_<hex>("
        if let Some(idx) = trimmed.find("@sub_") {
            let after_at = &trimmed[idx + 1..];
            if let Some(paren) = after_at.find('(') {
                let name = &after_at[..paren];
                if let Some(hex) = name.strip_prefix("sub_") {
                    if hex.chars().all(|c| c.is_ascii_hexdigit()) && trimmed.starts_with("define ")
                    {
                        defined.insert(name.to_string());
                    }
                }
            }
        }
    }
    // Pass 2: emit lines, skipping declares whose name is already
    // defined OR whose declare we've already emitted.
    let mut out = String::with_capacity(ir.len());
    let mut seen_declares: HashSet<String> = HashSet::new();
    for line in ir.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("declare ptr @sub_") {
            if let Some(paren_idx) = rest.find('(') {
                let hex_part = &rest[..paren_idx];
                if hex_part.chars().all(|c| c.is_ascii_hexdigit()) {
                    let name = format!("sub_{}", hex_part);
                    if defined.contains(&name) {
                        // A `define` exists for this name; the
                        // declare is redundant.
                        continue;
                    }
                    if !seen_declares.insert(hex_part.to_string()) {
                        // Already emitted this declare.
                        continue;
                    }
                }
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Rewrite the target triple and datalayout in lifted IR to `wasm32-unknown-unknown` before
/// `opt` runs, ensuring SROA and InstCombine use 32-bit pointers and `(i32, i64, i32)` State
/// signatures instead of splitting `%struct.State` with 64-bit host pointer arithmetic.
fn retarget_to_wasm32(ir: &str) -> String {
    let mut out = String::with_capacity(ir.len());
    let mut saw_datalayout = false;
    let mut saw_triple = false;
    for line in ir.lines() {
        let trimmed = line.trim_start();
        if !saw_datalayout && trimmed.starts_with("target datalayout = ") {
            out.push_str(
                "target datalayout = \
                 \"e-m:e-p:32:32-p10:8:8-p20:8:8-i64:64-n32:64-S128-ni:1:10:20\"\n",
            );
            saw_datalayout = true;
            continue;
        }
        if !saw_triple && trimmed.starts_with("target triple = ") {
            out.push_str("target triple = \"wasm32-unknown-unknown\"\n");
            saw_triple = true;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Strip `noalias` from lifted `sub_*` function arguments and declarations.
///
/// Cross-function alias analysis over `&mut` (`ptr noalias`) parameters can otherwise drop or
/// reorder constant-pool reads across unrelated functions in large translation units.
fn strip_noalias_from_sub_args(ir: &str) -> String {
    let mut out = String::with_capacity(ir.len());
    for line in ir.lines() {
        let trimmed = line.trim_start();
        // Match define/declare lines for sub_<hex> functions and
        // remove `noalias` from their arg types.
        if (trimmed.starts_with("define ") || trimmed.starts_with("declare "))
            && trimmed.contains("@sub_")
        {
            // Strip ` noalias` (with leading space) — only in arg
            // type lists (parens). Simple text replacement is safe
            // because `noalias` only appears in attribute positions.
            let stripped = line.replace(" noalias", "");
            out.push_str(&stripped);
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Strip all `!alias.scope` and `!noalias` metadata from linked IR, returning `(ir, count)`.
///
/// Because wasm shares one 32-bit linear address space for `%struct.State` and guest memory,
/// hardware disjointness assumptions are invalid and let EarlyCSE forward non-volatile register
/// loads across volatile guest stores. Removes both remill scopes and `tag_state_accesses` tags.
fn strip_alias_scope_metadata(ir: &str) -> (String, u32) {
    let mut out = String::with_capacity(ir.len());
    let mut n: u32 = 0;
    for line in ir.lines() {
        // Strip per-instruction `, !alias.scope`/`, !noalias` tails; metadata defs (`!0 = ...`) are dropped by LLVM.
        if line.contains("!alias.scope") || line.contains("!noalias") {
            let mut s = line.to_string();
            for tag in [", !alias.scope !", ", !noalias !"] {
                while let Some(pos) = s.find(tag) {
                    // Remove the tag keyword + its metadata id (digits) or
                    // an inline `!{...}` group.
                    let after = pos + tag.len();
                    let bytes = s.as_bytes();
                    let mut end = after;
                    if bytes.get(after) == Some(&b'{') {
                        // inline group `!{...}` — scan to matching brace
                        while end < bytes.len() && bytes[end] != b'}' {
                            end += 1;
                        }
                        if end < bytes.len() {
                            end += 1; // include '}'
                        }
                    } else {
                        while end < bytes.len() && bytes[end].is_ascii_digit() {
                            end += 1;
                        }
                    }
                    s.replace_range(pos..end, "");
                    n += 1;
                }
            }
            out.push_str(&s);
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    (out, n)
}

fn tag_state_accesses(ir: &str, settings: &WebLiftSettings) -> String {
    let mut out = String::with_capacity(ir.len() + 4 * 1024);
    let host_tail = format!(
        ", !alias.scope !{}, !noalias !{}",
        AZ_HOST_LIST_MD_ID, AZ_GUEST_LIST_MD_ID,
    );
    // `AZ_NO_HOST_SCOPE=1`: diagnostic toggle leaving host State/local accesses untagged
    // (conservative AA). Does not by itself replace volatile barriers for guest memory ordering.
    let disable_host_scope = settings.no_host_scope;

    for line in ir.lines() {
        if disable_host_scope {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let trimmed = line.trim_start();
        let is_load = trimmed.starts_with("load ")
            || (trimmed.starts_with('%')
                && trimmed.contains(" = load ")
                && !trimmed.contains(" = load atomic ")  // load atomic handled below by keyword
                || trimmed.contains(" = load atomic "));
        let is_store = trimmed.starts_with("store ");

        if !(is_load || is_store) {
            out.push_str(line);
            out.push('\n');
            continue;
        }

        // Lift-emitted `call ptr @__remill_*memory_*(...)` lines start
        // with `%X = call ...` and aren't load/store — already filtered
        // above.

        // Skip if metadata is already present (helper IR's memory ops
        // are pre-tagged with the guest scope).
        if line.contains("!alias.scope") || line.contains("!noalias") {
            out.push_str(line);
            out.push('\n');
            continue;
        }

        // Insert metadata before any trailing `; ...` comment, or at end of line.
        let comment_idx = line.find(';');
        if let Some(idx) = comment_idx {
            let before = line[..idx].trim_end();
            let after = &line[idx..];
            out.push_str(before);
            out.push_str(&host_tail);
            out.push_str("  ");
            out.push_str(after);
        } else {
            out.push_str(line.trim_end());
            out.push_str(&host_tail);
        }
        out.push('\n');
    }

    // Append string-named alias metadata definitions once so `llvm-link` merges identical
    // scope graphs without duplicate metadata ID errors.
    let domain_def_marker = format!("!{} = !", AZ_DOMAIN_MD_ID);
    if !out.contains(&domain_def_marker) {
        out.push_str(&format!(
            "\n; M10-B1.a alias-scope metadata (mirror of helper IR).\n!{az_domain_id} = \
             !{{!\"az_alias_domain\"}}\n!{az_guest_scope_id} = !{{!\"az_guest_scope\", \
             !{az_domain_id}}}\n!{az_host_scope_id} = !{{!\"az_host_scope\", \
             !{az_domain_id}}}\n!{az_guest_list} = !{{!{az_guest_scope_id}}}\n!{az_host_list} = \
             !{{!{az_host_scope_id}}}\n",
            az_domain_id = AZ_DOMAIN_MD_ID,
            az_guest_scope_id = AZ_GUEST_SCOPE_MD_ID,
            az_host_scope_id = AZ_HOST_SCOPE_MD_ID,
            az_guest_list = AZ_GUEST_LIST_MD_ID,
            az_host_list = AZ_HOST_LIST_MD_ID,
        ));
    }

    out
}

/// Scan ARM64 instructions for `adrp` (and PC-relative `ldr` literal) targets, returning
/// 4 KiB-aligned native page addresses so data mirroring ships only referenced pages.
///
/// Target page = `(pc & ~0xFFF) + (sign_extend(imm21, 33) << 12)`.
#[cfg(target_arch = "aarch64")]
fn scan_arm64_adrp_pages(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut offset = 0;
    while offset + 4 <= fn_bytes.len() {
        let instr = u32::from_le_bytes([
            fn_bytes[offset],
            fn_bytes[offset + 1],
            fn_bytes[offset + 2],
            fn_bytes[offset + 3],
        ]);
        let pc = fn_addr.wrapping_add(offset);
        // ADR / ADRP family: bits 28..24 = 10000. Bit 31 = 0 -> ADR
        // (byte-offset, +/-1 MiB), 1 -> ADRP (page-offset, +/-4 GiB shifted).
        if ((instr >> 24) & 0x1F) == 0x10 {
            let immlo = (instr >> 29) & 0x3;
            let immhi = (instr >> 5) & 0x7FFFF;
            let imm21 = (immhi << 2) | immlo;
            let signed_imm: i64 = if imm21 & (1 << 20) != 0 {
                (imm21 as i64) | !0x1F_FFFF_i64
            } else {
                imm21 as i64
            };
            let target = if (instr >> 31) == 1 {
                // ADRP: shift << 12, target is page-aligned
                let pc_page = pc & !0xFFF;
                (pc_page as i64).wrapping_add(signed_imm << 12) as usize
            } else {
                // ADR: byte offset from current PC
                (pc as i64).wrapping_add(signed_imm) as usize
            };
            // Round to page boundary for the mirror.
            out.push(target & !0xFFF);
        }
        // LDR (literal): pc-relative load with embedded immediate.
        // Encoding bits 31..30 + 29..27 = `00/01_011_<v=0>_00`
        // For 32-bit/64-bit non-vector LDR-literal: top 8 bits == 0x18 (i32)
        // or 0x58 (i64). immediate19 at bits 23..5, shifted << 2.
        else if (instr >> 24) == 0x18 || (instr >> 24) == 0x58 {
            let imm19 = (instr >> 5) & 0x7FFFF;
            let signed_imm: i64 = if imm19 & (1 << 18) != 0 {
                ((imm19 as i64) | !0x7FFFF_i64) << 2
            } else {
                (imm19 as i64) << 2
            };
            let target = (pc as i64).wrapping_add(signed_imm) as usize;
            out.push(target & !0xFFF);
        }
        offset += 4;
    }
    out
}

/// Build `--extra_data` (`"<synth_hex>:<bytes_hex>;..."`) for `remill-lift-17` containing
/// referenced `.rodata` jump tables and constants rebased to `lift_addr` synthetic space
/// (`synth_target = real_target + (lift_addr - fn_addr)`), so devirtualization decodes tables exactly.
fn build_extra_data(bytes: &[u8], fn_addr: usize, lift_addr: u64) -> String {
    let synth_off = (lift_addr as i128) - (fn_addr as i128);
    let mut regions: Vec<String> = Vec::new();
    let mut total = 0usize;
    for (raddr, len) in scan_guest_data_accesses(bytes, fn_addr) {
        if len == 0 || len > 65536 {
            continue;
        }
        if total + len > 8_000_000 {
            // Cap total `--extra_data` payload at 8 MB (long arg lists spill to `--flagfile`).
            eprintln!(
                "[azul-web]   ⚠ extra_data cap hit at {} regions ({} bytes) — later jump tables \
                 will NOT devirtualize",
                regions.len(),
                total
            );
            break;
        }
        // SAFETY: (raddr, len) are adrp+ldr-referenced ranges in the live dylib's
        // read-only data — the same ranges the wasm data-mirror reads.
        let data = unsafe { std::slice::from_raw_parts(raddr as *const u8, len) };
        let synth = ((raddr as i128) + synth_off) as u64;
        // Translate 8-byte-aligned native image pointers (e.g. absolute jump tables) to synth
        // addresses before passing to remill so devirtualized targets resolve in synth space.
        let mut owned = data.to_vec();
        if let Some(tab) = symbol_table::get() {
            let mis = (synth % 8) as usize;
            let start = if mis == 0 { 0 } else { 8 - mis };
            let mut i = start;
            while i + 8 <= owned.len() {
                let v = u64::from_le_bytes(owned[i..i + 8].try_into().unwrap()) as usize;
                if v > 0x1_0000 {
                    if let Some(sv) = tab.native_to_synth(v) {
                        owned[i..i + 8].copy_from_slice(&(sv as u64).to_le_bytes());
                    }
                }
                i += 8;
            }
        }
        regions.push(format!("{:x}:{}", synth, bytes_to_hex(&owned)));
        total += len;
    }
    regions.join(";")
}

#[cfg(target_arch = "aarch64")]
fn scan_arm64_adrp_accesses(fn_bytes: &[u8], fn_addr: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut adrp_targets: [Option<usize>; 32] = [None; 32];
    let mut offset = 0;
    while offset + 4 <= fn_bytes.len() {
        let instr = u32::from_le_bytes([
            fn_bytes[offset],
            fn_bytes[offset + 1],
            fn_bytes[offset + 2],
            fn_bytes[offset + 3],
        ]);
        let pc = fn_addr.wrapping_add(offset);

        // `ADR` (bit 31 = 0, byte-aligned) / `ADRP` (bit 31 = 1, page-aligned):
        // `ADR` is used by inline LLVM jump tables (`ADR Xj, table; LDRB; ADD; BR`), so emit
        // a conservative 256-byte range when `ADR` is followed by indexed table loads.
        if ((instr >> 24) & 0x1F) == 0x10 {
            let immlo = (instr >> 29) & 0x3;
            let immhi = (instr >> 5) & 0x7FFFF;
            let imm21 = (immhi << 2) | immlo;
            let signed_imm: i64 = if imm21 & (1 << 20) != 0 {
                (imm21 as i64) | !0x1F_FFFF_i64
            } else {
                imm21 as i64
            };
            let target = if (instr >> 31) == 1 {
                let pc_page = pc & !0xFFF;
                (pc_page as i64).wrapping_add(signed_imm << 12) as usize
            } else {
                (pc as i64).wrapping_add(signed_imm) as usize
            };
            let rd = (instr & 0x1F) as usize;
            adrp_targets[rd] = Some(target);
            if (instr >> 31) == 0 {
                // ADR: target is exact. Emit a conservative byte range
                // for jump-table content immediately after the ADR.
                out.push((target, 256));
            }
            offset += 4;
            continue;
        }

        // `LDRB` register UXTW (`(instr & 0xFFE0_0C00) == 0x3860_0800`): indexed byte
        // jump-table lookup; emit a conservative 256-byte range from the known base address.
        if (instr & 0xFFE0_0C00) == 0x3860_0800 {
            let rn = ((instr >> 5) & 0x1F) as usize;
            if let Some(base) = adrp_targets[rn] {
                out.push((base, 256));
            }
            let rt = (instr & 0x1F) as usize;
            adrp_targets[rt] = None;
            offset += 4;
            continue;
        }

        // `LDRH` register `UXTW`/`LSL #1` (`0x78` top byte): halfword jump-table lookup for
        // large enum matches (e.g. 179-variant `CssProperty`); emit 512 bytes (256 halfword
        // entries) from the base address so devirtualization reads all arms.
        if (instr & 0xFFE0_0C00) == 0x7860_0800 {
            let rn = ((instr >> 5) & 0x1F) as usize;
            if let Some(base) = adrp_targets[rn] {
                out.push((base, 512));
            }
            let rt = (instr & 0x1F) as usize;
            adrp_targets[rt] = None;
            offset += 4;
            continue;
        }

        // ADD (immediate, 64-bit): top 8 bits == 0x91 (with shift=0,
        // S=0). Encoding: sf=1, op=0, S=0, 100010, sh, imm12, Rn, Rd.
        // Use 0xFF800000 mask to match (sf=1, opc=00100010, sh=0/1).
        if (instr & 0xFF80_0000) == 0x9100_0000 {
            let sh = (instr >> 22) & 0x1;
            let imm12 = ((instr >> 10) & 0xFFF) as usize;
            let rn = ((instr >> 5) & 0x1F) as usize;
            let rd = (instr & 0x1F) as usize;
            if let Some(base) = adrp_targets[rn] {
                let lo12 = if sh == 1 { imm12 << 12 } else { imm12 };
                let new_target = base.wrapping_add(lo12);
                // Propagate to Rd.
                adrp_targets[rd] = Some(new_target);
                // Emit a 64-byte range for pointer bases in case the address crosses into another call.
                out.push((new_target, 64));
            } else {
                adrp_targets[rd] = None;
            }
            offset += 4;
            continue;
        }

        // `MOV Xd, Xm` (`ORR Xd, XZR, Xm`, `(instr & 0xFFE0_03E0) == 0xAA00_03E0`):
        // propagate tracked `adrp` target from `Rm` to `Rd`.
        if (instr & 0xFFE0_FC1F) == 0xAA00_03E0 {
            let rm = ((instr >> 16) & 0x1F) as usize;
            let rd = (instr & 0x1F) as usize;
            adrp_targets[rd] = adrp_targets[rm];
            offset += 4;
            continue;
        }

        // `LDUR`/`STUR` (unscaled signed 9-bit `imm9` at bits 20..12; bits 11..10 = 00, bit 21 = 0):
        // top bytes `0xF8`/`0xB8`/`0x78`/`0x38`/`0xFC`/`0xBC`, plus `0x3C` with bit 23 = 1 for `Q`.
        // Exclude `0x3D` (scaled unsigned-offset `LDR`, not `LDUR`) so `LDR Q` uses `imm12 * 16`.
        let top8_unscaled = instr >> 24;
        let unscaled_w_for_top8: Option<usize> =
            if top8_unscaled == 0x3C && ((instr >> 23) & 1) == 1 {
                Some(16)
            } else {
                match top8_unscaled {
                    0xF8 | 0xFC => Some(8),
                    0xB8 | 0xBC => Some(4),
                    0x78 | 0x7C => Some(2),
                    0x38 | 0x3C => Some(1),
                    _ => None,
                }
            };
        if let Some(w) = unscaled_w_for_top8 {
            if ((instr >> 21) & 0x1) == 0 && ((instr >> 10) & 0x3) == 0 {
                let imm9_raw = ((instr >> 12) & 0x1FF) as i32;
                let imm9: i32 = if imm9_raw & 0x100 != 0 {
                    imm9_raw | !0x1FF
                } else {
                    imm9_raw
                };
                let rn = ((instr >> 5) & 0x1F) as usize;
                let rt = (instr & 0x1F) as usize;
                if let Some(base) = adrp_targets[rn] {
                    let target = (base as isize).wrapping_add(imm9 as isize) as usize;
                    out.push((target, w));
                    adrp_targets[rt] = None;
                }
                offset += 4;
                continue;
            }
        }

        // `LDP`/`STP` pair load/store (width/scale from `opc[31..30]` and `V[26]`):
        // - GPR (`V=0`): `X` (`0xA940`/`0xA900`, `w=16,s=8`), `W` (`0x2940`/`0x2900`, `w=8,s=4`)
        // - SIMD (`V=1`): `Q` (`0xAD40`, `w=32,s=16`), `D` (`0x6D40`, `w=16,s=8`), `S` (`0x2D40`, `w=8,s=4`)
        // across signed-offset, pre-index, and post-index encodings.
        let masked = instr & 0xFFC0_0000;
        let is_ldp_stp_family = {
            // top10 must be `XX_0_011_010_X` (signed-offset)
            // or `XX_0_011_011_X` (pre/post-index) for GPR (V=0)
            // or `XX_1_011_010_X` / `XX_1_011_011_X` for SIMD (V=1).
            let top10 = (instr >> 22) & 0x3FF;
            // Match the 24 valid `(bits 31..22)` `LDP`/`STP` masks directly for GPR and SIMD variants.
            const LDP_STP_MASKS: &[u32] = &[
                // GPR X
                0xA940_0000,
                0xA900_0000,
                0xA9C0_0000,
                0xA980_0000,
                0xA8C0_0000,
                0xA880_0000,
                // GPR W
                0x2940_0000,
                0x2900_0000,
                0x29C0_0000,
                0x2980_0000,
                0x28C0_0000,
                0x2880_0000,
                // SIMD Q
                0xAD40_0000,
                0xAD00_0000,
                0xADC0_0000,
                0xAD80_0000,
                0xACC0_0000,
                0xAC80_0000,
                // SIMD D
                0x6D40_0000,
                0x6D00_0000,
                0x6DC0_0000,
                0x6D80_0000,
                0x6CC0_0000,
                0x6C80_0000,
                // SIMD S
                0x2D40_0000,
                0x2D00_0000,
                0x2DC0_0000,
                0x2D80_0000,
                0x2CC0_0000,
                0x2C80_0000,
            ];
            let _ = top10;
            LDP_STP_MASKS.iter().any(|m| masked == *m)
        };
        if is_ldp_stp_family {
            // opc[1:0] at bits 31..30 selects size; V at bit 26 selects GPR vs SIMD.
            let opc = (instr >> 30) & 0x3;
            let v = (instr >> 26) & 0x1;
            let (width, scale): (usize, usize) = match (v, opc) {
                (0, 0) => (8, 4),   // LDP/STP W
                (0, 2) => (16, 8),  // LDP/STP X
                (1, 0) => (8, 4),   // LDP/STP S
                (1, 1) => (16, 8),  // LDP/STP D
                (1, 2) => (32, 16), // LDP/STP Q
                _ => {
                    offset += 4;
                    continue;
                }
            };
            // imm7 at bits 21..15, sign-extended.
            let imm7_raw = ((instr >> 15) & 0x7F) as i32;
            let imm7: i32 = if imm7_raw & 0x40 != 0 {
                imm7_raw | !0x7F
            } else {
                imm7_raw
            };
            let byte_imm = (imm7 as isize) * (scale as isize);
            let rn = ((instr >> 5) & 0x1F) as usize;
            if let Some(base) = adrp_targets[rn] {
                let target = (base as isize).wrapping_add(byte_imm) as usize;
                out.push((target, width));
            }
            // LDP loads into two regs — both become "unknown" addresses.
            // For GPR variants this is meaningful; for SIMD it has no
            // effect because adrp_targets indexes GPRs only.
            if v == 0 {
                let rt = (instr & 0x1F) as usize;
                let rt2 = ((instr >> 10) & 0x1F) as usize;
                adrp_targets[rt] = None;
                adrp_targets[rt2] = None;
            }
            offset += 4;
            continue;
        }

        // Scaled `LDR`/`STR` unsigned-offset (plus unscaled `0xF8`/`0xB8`):
        // `0xF9`/`0xFD`=8B, `0xB9`/`0xBD`=4B, `0x79`=2B, `0x39`=1B.
        // Stores use the same address calculation and are treated identically for mirroring.
        let top8 = instr >> 24;
        let (width, scale): (usize, usize) = match top8 {
            0xF9 | 0xFD => (8, 8),
            0xB9 | 0xBD => (4, 4),
            0x79 | 0x7D => (2, 2),
            // Match 128-bit SIMD `LDR Qt` (`top8 == 0x3D`, bit 23 = 1) before the 8-bit `0x3D`
            // arm so 16-byte constant-pool loads mirror all 16 bytes instead of 1.
            0x3D if (instr >> 23) & 1 == 1 => (16, 16),
            0x39 | 0x3D => (1, 1),
            _ => {
                offset += 4;
                continue;
            }
        };
        let imm12 = ((instr >> 10) & 0xFFF) as usize;
        let rn = ((instr >> 5) & 0x1F) as usize;
        let rt = (instr & 0x1F) as usize;
        if let Some(base) = adrp_targets[rn] {
            let target = base.wrapping_add(imm12 * scale);
            out.push((target, width));
            // Propagate the loaded value's tracking: we can't know
            // what's at the target without reading memory at compile
            // time; clear Rt as a known-address.
            adrp_targets[rt] = None;
        }
        offset += 4;
    }
    out
}

/// Scan ARM64 bytes for `adrp Xd, page` followed by `add Xd2, Xd, #lo12` materializing a
/// code address; callers filter targets through `SymbolTable::resolve` to discard data refs.
#[cfg(target_arch = "aarch64")]
fn scan_arm64_adrp_add_code_targets(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
    let mut out = Vec::new();
    // reg -> page value materialized by the most recent adrp
    let mut pages: [Option<i64>; 32] = [None; 32];
    let mut offset = 0;
    while offset + 4 <= fn_bytes.len() {
        let instr = u32::from_le_bytes([
            fn_bytes[offset],
            fn_bytes[offset + 1],
            fn_bytes[offset + 2],
            fn_bytes[offset + 3],
        ]);
        let pc = fn_addr.wrapping_add(offset);
        // ADRP: bit31=1, bits 28..24 = 0b10000.
        if (instr >> 31) == 1 && ((instr >> 24) & 0x1F) == 0x10 {
            let rd = (instr & 0x1F) as usize;
            let immlo = ((instr >> 29) & 0x3) as u32;
            let immhi = ((instr >> 5) & 0x7FFFF) as u32;
            let imm21 = ((immhi << 2) | immlo) as i64;
            let signed = if imm21 & (1 << 20) != 0 {
                imm21 | !0x1F_FFFF_i64
            } else {
                imm21
            };
            let page = ((pc & !0xFFF) as i64).wrapping_add(signed << 12);
            pages[rd] = Some(page);
        }
        // ADD (immediate, 64-bit): sf=1 op=0 S=0 -> bits 31..23 = 1_0_0_100010, sh at bit 22.
        else if (instr >> 23) == 0b1_0_0_100010 {
            let rn = ((instr >> 5) & 0x1F) as usize;
            let rd = (instr & 0x1F) as usize;
            let sh = (instr >> 22) & 1;
            let imm12 = ((instr >> 10) & 0xFFF) as i64;
            if let Some(page) = pages[rn] {
                let target = page.wrapping_add(if sh == 1 { imm12 << 12 } else { imm12 });
                if target > 0 {
                    out.push(target as usize);
                }
            }
            // The add overwrites rd — if rd held a page, it no longer does
            // (unless rd==rn, where the result is the target, not a page).
            if rd != rn {
                pages[rd] = None;
            }
        }
        offset += 4;
    }
    out
}

#[cfg(target_arch = "aarch64")]
fn scan_arm64_bl_b_targets(fn_bytes: &[u8], fn_addr: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut offset = 0;
    while offset + 4 <= fn_bytes.len() {
        let instr = u32::from_le_bytes([
            fn_bytes[offset],
            fn_bytes[offset + 1],
            fn_bytes[offset + 2],
            fn_bytes[offset + 3],
        ]);
        let opcode_top6 = instr >> 26;
        // BL = 0b100101 (0x25), B = 0b000101 (0x05). Both use imm26.
        if opcode_top6 == 0x25 || opcode_top6 == 0x05 {
            let imm26 = instr & 0x03FF_FFFF;
            // Sign-extend 26 bits → i32.
            let signed: i32 = if imm26 & (1 << 25) != 0 {
                (imm26 | 0xFC00_0000) as i32
            } else {
                imm26 as i32
            };
            let pc = fn_addr.wrapping_add(offset);
            let target = (pc as isize).wrapping_add((signed as isize) * 4);
            if target >= 0 {
                out.push(target as usize);
            }
        }
        offset += 4;
    }
    out
}

/// Parse a post-rewrite `sub_<hex>` symbol name into its canonical address.
fn parse_sub_hex_as_addr(sym_name: &str) -> Option<usize> {
    let hex = sym_name.strip_prefix("sub_")?;
    usize::from_str_radix(hex, 16).ok()
}

/// Re-encode LLVM `0xK...` x87 80-bit float literals as `f64` bit patterns (normals re-biased
/// 16383 -> 1023 without explicit integer bit), leaving malformed literals for `llc` to reject.
fn rewrite_fp80_literals(ir: &str) -> String {
    let mut out = String::with_capacity(ir.len());
    let mut rest = ir;
    while let Some(pos) = rest.find("0xK") {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + 3..];
        let hex_len = tail
            .char_indices()
            .take_while(|(_, c)| c.is_ascii_hexdigit())
            .count();
        if hex_len != 20 {
            out.push_str("0xK");
            rest = tail;
            continue;
        }
        let (hex, after) = tail.split_at(20);
        let se = u16::from_str_radix(&hex[..4], 16).unwrap_or(0);
        let mant = u64::from_str_radix(&hex[4..], 16).unwrap_or(0);
        let sign = ((se >> 15) as u64) << 63;
        let exp = (se & 0x7FFF) as i64;
        let bits = if exp == 0 && mant == 0 {
            sign
        } else {
            let e64 = exp - 16383 + 1023;
            if e64 <= 0 || e64 >= 0x7FF {
                sign | if e64 >= 0x7FF {
                    0x7FF0_0000_0000_0000
                } else {
                    0
                }
            } else {
                sign | ((e64 as u64) << 52) | ((mant >> 11) & 0x000F_FFFF_FFFF_FFFF)
            }
        };
        out.push_str(&format!("0x{:016X}", bits));
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Demote `x86_fp80` operations to `double` in lifted IR so `llc`'s wasm backend does not
/// assert and force a Leaf stub. Returns `None` if unsupported bit-pattern casts remain so
/// the lift fails loudly instead of silently mis-lowering.
fn demote_x86_fp80(ir: &str) -> Option<String> {
    if !ir.contains("x86_fp80") {
        return None;
    }
    // Conversions between fp80 and another float width would need real SSA
    // surgery (the value changes type mid-chain), so those still bail.
    for bad in ["fptrunc x86_fp80", "fpext x86_fp80", "to x86_fp80"] {
        if ir.contains(bad) {
            return None;
        }
    }
    // Leave functions with `bitcast i80 ... to x86_fp80` untouched (the wasm backend cannot
    // legalize `i80` shifts/truncs); demote only direct float-domain `x86_fp80` forms.
    if ir.contains("bitcast i80") {
        return None;
    }
    let out = ir.to_string();
    // Re-encode `0xK` + 20-hex fp80 literals to `0x` + 16-hex `f64` bit patterns.
    let out = rewrite_fp80_literals(&out);
    Some(out.replace("x86_fp80", "double").replace(".f80", ".f64"))
}

/// Rewrite every `@sub_<hex>[.N]` token in lifted IR to `@sub_<canonical_addr_hex>` via the
/// `SymbolTable` chain map, unifying `.N` duplicates, PLT stubs, and tail-call shims.
fn rewrite_sub_names_to_canonical(
    ir: &str,
    table: &symbol_table::SymbolTable,
    _fn_addr: usize,
    _lift_addr: u64,
) -> String {
    // IR `sub_<hex>` tokens are already in synthetic space (`--address=entry.synthetic_addr`);
    // chase the synth chain to canonical synth (`_fn_addr` and `lift_addr` are kept for callers).
    let mut out = String::with_capacity(ir.len() + 128);
    let bytes = ir.as_bytes();
    let mut cursor = 0;
    while let Some(rel) = ir[cursor..].find("@sub_") {
        let abs = cursor + rel;
        out.push_str(&ir[cursor..abs]);
        // Now at "@sub_". Consume the prefix.
        let hex_start = abs + 5;
        let mut j = hex_start;
        while j < bytes.len() && bytes[j].is_ascii_hexdigit() {
            j += 1;
        }
        if j == hex_start {
            // Not a real `@sub_<hex>` — emit prefix verbatim and advance.
            out.push_str("@sub_");
            cursor = hex_start;
            continue;
        }
        let hex_end = j;
        let mut end = hex_end;
        // Optional `.<N>` decimal suffix — consume so the rewrite
        // collapses `.N` variants to the same canonical name.
        if end + 1 < bytes.len() && bytes[end] == b'.' {
            let suffix_start = end + 1;
            let mut m = suffix_start;
            while m < bytes.len() && bytes[m].is_ascii_digit() {
                m += 1;
            }
            if m > suffix_start {
                end = m;
            }
        }
        let hex = &ir[hex_start..hex_end];
        match usize::from_str_radix(hex, 16) {
            Ok(raw_synth) => {
                // Synth-space stub chain follow.
                let canonical_synth = table.resolve_synth(raw_synth).unwrap_or(raw_synth);
                out.push_str(&format!("@sub_{:x}", canonical_synth));
            }
            Err(_) => {
                // Hex didn't parse — leave the original token intact.
                out.push_str(&ir[abs..end]);
            }
        }
        cursor = end;
    }
    out.push_str(&ir[cursor..]);
    out
}

// Branch extern classification lives on `SymbolTable` entries (`entry.classification`).

/// Per-extern resolution info passed to [`emit_helper_ir`]; `None` classification emits an
/// external import rather than a helper body.
#[derive(Debug, Clone)]
pub struct ResolvedBranchExtern {
    /// The `sub_<canonical_addr_hex>` name as it appears in the
    /// rewritten lifted IR. The `<hex>` is the symbol's canonical
    /// post-chain address.
    pub sym_name: String,
    /// SymbolTable classification, or `None` if the canonical
    /// address wasn't in the table (rare; surfaces a missed image).
    pub classification: Option<SymFnClass>,
}

/// Run a lift-pipeline tool, retrying transient Windows process-init failures (`0xC0000142`
/// `STATUS_DLL_INIT_FAILED` / `0xC0000017` `STATUS_NO_MEMORY`). Spills oversized command lines
/// into flagfiles under `<flag_dir>/azul-flagfiles`.
fn run_tool(
    prog: &Path,
    args: &[&str],
    fn_name: &str,
    flag_dir: &Path,
) -> Result<(), TranspileError> {
    #[cfg(target_os = "windows")]
    {
        const TRANSIENT: &[i64] = &[0xC000_0142u32 as i32 as i64, 0xC000_0017u32 as i32 as i64];
        let mut last_err = None;
        for attempt in 0..4 {
            match run_tool_once(prog, args, fn_name, flag_dir) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    let transient = TRANSIENT.iter().any(|c| {
                        let hex = format!("{:x}", *c as u32);
                        e.reason.contains(&hex) || e.reason.contains(&format!("{}", c))
                    });
                    if transient && attempt < 3 {
                        eprintln!(
                            "[azul-web]   run_tool({}) transient failure (attempt {}): {} — \
                             retrying",
                            prog.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                            attempt + 1,
                            e.reason.lines().next().unwrap_or("")
                        );
                        // brief backoff lets the spawn-storm drain
                        std::thread::sleep(std::time::Duration::from_millis(
                            150 * (attempt as u64 + 1),
                        ));
                        last_err = Some(e);
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        return Err(last_err.unwrap());
    }
    #[cfg(not(target_os = "windows"))]
    {
        run_tool_once(prog, args, fn_name, flag_dir)
    }
}

fn run_tool_once(
    prog: &Path,
    args: &[&str],
    fn_name: &str,
    flag_dir: &Path,
) -> Result<(), TranspileError> {
    // only Windows spills long argument sets into files
    #[cfg(not(target_os = "windows"))]
    let _ = flag_dir;
    // On Windows (`CreateProcess` 32,767-char limit), spill long `--flag value` pairs for
    // `remill-lift` into a gflags `--flagfile=<path>`.
    #[cfg(target_os = "windows")]
    {
        let total: usize = args.iter().map(|a| a.len() + 3).sum::<usize>() + prog.as_os_str().len();
        let pairwise = args.len() % 2 == 0
            && args
                .chunks(2)
                .all(|c| c[0].starts_with("--") && !c[1].starts_with("--"));
        // Non-pairwise long arg sets (wasm-ld with hundreds of .o
        // paths, llc/opt) use LLVM's @response-file expansion instead
        // of gflags' --flagfile.
        if total > 30_000 && !pairwise {
            let mut content = String::with_capacity(total + args.len() * 2);
            for a in args {
                // Quote only whitespace-containing args in LLVM `@response` files (backslashes are literal).
                if a.contains(' ') {
                    content.push('"');
                    content.push_str(a);
                    content.push('"');
                } else {
                    content.push_str(a);
                }
                content.push('\n');
            }
            let dir = flag_dir.join("azul-flagfiles");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!(
                "{}-{}.rsp",
                sanitize_filename(fn_name),
                std::process::id()
            ));
            std::fs::write(&path, content).map_err(|e| TranspileError {
                fn_name: fn_name.to_string(),
                reason: format!("rsp write {}: {e}", path.display()),
            })?;
            let rsp_arg = format!("@{}", path.display());
            let out = Command::new(prog)
                .arg(&rsp_arg)
                .output()
                .map_err(|e| TranspileError {
                    fn_name: fn_name.to_string(),
                    reason: format!("spawn {}: {e}", prog.display()),
                })?;
            let _ = std::fs::remove_file(&path);
            if !out.status.success() {
                return Err(TranspileError {
                    fn_name: fn_name.to_string(),
                    reason: format!(
                        "{} failed (rsp): {}\nstderr: {}",
                        prog.display(),
                        out.status,
                        String::from_utf8_lossy(&out.stderr).trim()
                    ),
                });
            }
            return Ok(());
        }
        if total > 30_000 && pairwise {
            let mut content = String::with_capacity(total + args.len());
            for c in args.chunks(2) {
                content.push_str(c[0]);
                content.push('=');
                content.push_str(c[1]);
                content.push('\n');
            }
            let dir = flag_dir.join("azul-flagfiles");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!(
                "{}-{}.flags",
                sanitize_filename(fn_name),
                std::process::id()
            ));
            std::fs::write(&path, content).map_err(|e| TranspileError {
                fn_name: fn_name.to_string(),
                reason: format!("flagfile write {}: {e}", path.display()),
            })?;
            let flagfile_arg = format!("--flagfile={}", path.display());
            let out = Command::new(prog)
                .arg(&flagfile_arg)
                .output()
                .map_err(|e| TranspileError {
                    fn_name: fn_name.to_string(),
                    reason: format!("spawn {}: {e}", prog.display()),
                })?;
            if !out.status.success() {
                // Preserve the flagfile on tool failure so crash inputs (`bytes` + `extra_data`) remain reproducible.
                return Err(TranspileError {
                    fn_name: fn_name.to_string(),
                    reason: format!(
                        "{} failed (flagfile): {}\nrepro: {} --flagfile={}\nstderr: {}",
                        prog.display(),
                        out.status,
                        prog.display(),
                        path.display(),
                        String::from_utf8_lossy(&out.stderr).trim()
                    ),
                });
            }
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
    }
    let out = Command::new(prog)
        .args(args)
        .output()
        .map_err(|e| TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!("spawn {}: {e}", prog.display()),
        })?;
    if !out.status.success() {
        return Err(TranspileError {
            fn_name: fn_name.to_string(),
            reason: format!(
                "{} failed: {}\nstderr: {}",
                prog.display(),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
#[path = "transpiler_remill_test.rs"]
mod transpiler_remill_test;
