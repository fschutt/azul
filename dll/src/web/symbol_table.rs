//! Process-wide [`SymbolTable`] for the web-transpiler lift pipeline.
//!
//! Built once at startup from loaded Mach-O (`LC_SYMTAB`/`LC_DYSYMTAB`), ELF (`.symtab`/`.got.plt`),
//! or PE/PDB images via `goblin`, providing a single source of truth for:
//! - `lookup(addr)`: direct entry at `addr` without chasing stubs (`Stub` vs `Function` vs `Data`).
//! - `resolve(addr)`: chases PLT/tail-call stub chains (PLT -> GOT -> real target).
//! - `canonical_name_for(addr)`: post-chain name used to normalize lifted `sub_<hex>` references.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::OnceLock,
};

use super::classify::{ApiClassification, FnClass as ApiFnClass};

/// Process-wide `SymbolTable`, initialized once in `run_web` after `classify_api_functions`
/// so the stub-aware `Transpiler` trait stays decoupled from `goblin`.
static SYMBOL_TABLE: OnceLock<SymbolTable> = OnceLock::new();

/// Install the process-wide SymbolTable. Returns `false` if a table
/// was already installed (the first call wins; subsequent calls are
/// no-ops so tests don't fight over the slot).
pub fn install(table: SymbolTable) -> bool {
    SYMBOL_TABLE.set(table).is_ok()
}

/// Returns the process-wide `SymbolTable`, or `None` if uninitialized (lift falls back to `dladdr`).
pub fn get() -> Option<&'static SymbolTable> {
    SYMBOL_TABLE.get()
}

/// Classification of `Az*` symbols from `api.json`.
///
/// When `shards` is enabled (`WebLiftSettings::shards`: `AZ_ENABLE_SHARDS` set and
/// `AZ_BUNDLED_LEGACY` unset), `api.json::Framework` symbols classify as [`FnClass::BoundaryImport`]
/// instead of [`FnClass::Recursable`] so lifting stops at shard boundaries.
#[derive(Debug, Clone, Default)]
struct ApiClasses {
    by_name: HashMap<String, ApiFnClass>,
    shards: bool,
}

/// Kind of symbol entry. The lift pipeline switches on this to decide
/// whether to lift the bytes directly (`Function`), to chase through
/// to a sibling entry (`Stub`), or to skip lifting (`Data`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymKind {
    /// Defined code symbol with bytes available for lifting.
    Function,
    /// Mach-O `__TEXT.__stubs` / ELF `.plt` trampoline. The target
    /// field is the canonical address of the real callee (computed
    /// at table-build time by walking the indirect-symtab + dlsym).
    Stub { target: usize },
    /// Data symbol (e.g. global). Not lifted; reserved for future
    /// const-pool hoisting (M8.9+).
    Data,
}

/// Per-symbol classification controlling helper-IR body emission and recursive lifting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FnClass {
    /// `Az*` C API surface and workspace crates (`azul_core`, `azul_layout`, ...); lift and
    /// walk targets recursively.
    Recursable,
    /// `Az*` framework symbol shipped as its own per-fn wasm shard: emitted as an undefined
    /// `declare` (env-import under `--allow-undefined`) and wired to `env.sub_<canonical_hex>` at
    /// instantiation instead of being recursively lifted.
    BoundaryImport,
    /// `__rust_alloc` / `__rust_alloc_zeroed`; helper IR bumps `@__az_bump_ptr` by `X0` and
    /// returns the prior pointer. See `emit_helper_ir` `BranchExternKind::RustAlloc`.
    BumpAlloc,
    /// Windows `HeapAlloc(heap, flags, dwBytes)` wrapper (`std::sys::alloc::windows::process_heap_alloc`),
    /// which LTO can leave in statically linked binaries. Same bump allocator body as
    /// [`FnClass::BumpAlloc`], but reads byte size from the third argument rather than the first.
    BumpAllocWinHeap,
    /// `__rust_realloc(old_ptr, old_size, align, new_size)`; bumps `@__az_bump_ptr` by `new_size`,
    /// copies `min(old_size, new_size)` bytes, and returns the new pointer (old region is not reused).
    BumpRealloc,
    /// `__rust_dealloc(ptr, size, align)`; helper IR emits a no-op because the bump allocator never
    /// frees (kept distinct from `Leaf` for explicit classifier reporting).
    BumpDealloc,
    /// `__az_call_indirect(tidx, refany_lo, refany_hi, info_ptr)`.
    /// Helper IR lowers to wasm `call_indirect` via the imported
    /// `__indirect_function_table`.
    CallIndirect,
    /// `__az_call_indirect_layout4(tidx, refany_lo, refany_hi, info_ptr, out_ptr)`: 4-arg
    /// `call_indirect` for layout wrappers using [`Pcs::HiddenPtrReturn`] (`out_ptr` seeds `X8`
    /// for AAPCS64 indirect return; signature `(i64, i64, i32, i32) -> i32`).
    CallIndirectLayout4,
    /// `__az_resolve_callback(fn_addr)`. Helper IR emits a JS-import
    /// bridge that returns a table index.
    ResolveCallback,
    /// `__az_host_post(id, msg_ptr, msg_len)`: a resumable request leaves the lifted code for the
    /// web host (`azul_layout::request::host`). Helper IR emits a bridge to the JS import
    /// `__az_host_request(id, ptr, len)` (three arguments: the x86-64 lift reads four registers at
    /// most); the answer comes back through the lifted `AzRequest_hostAnswer` entry.
    HostRequest,
    /// `std::sys::random::hashmap_random_keys() -> (u64, u64)`: `getentropy` syscall wrapper for
    /// `RandomState` SipHash keys; helper IR returns a fixed non-zero seed in `X0:X1` so lifted
    /// `HashMap`s hash and probe consistently (a zero `Leaf` stub produces degenerate maps).
    HashmapRandomKeys,
    /// `std::env::var_os(key) -> Option<OsString>`: browser wasm has no host environment block.
    /// Helper IR zeroes the sret buffer (`Option<OsString>` uses the null-pointer niche, so
    /// all-zero encodes `None`) rather than leaving uninitialized guest stack in sret.
    EnvVarOs,
    /// MSVC stack-probe thunk (`__chkstk` / `_alloca_probe` / `_chkstk`). Win-x64 prologue callers
    /// pass frame size in `RAX` and immediately execute `sub rsp, rax`, requiring `RAX` to return
    /// unchanged. Helper IR emits an empty body leaving `RAX` intact (wasm has no guard pages).
    ChkStk,
    /// External leaf symbol emitted as a typed wasm env-import (system libraries, libc,
    /// `libdyld`, `libpthread`, `core::panicking`).
    Leaf,
    /// Out-of-image libc `memcpy` / `memmove` (`X0=dest, X1=src, X2=n -> X0`); helper IR emits
    /// `@llvm.memmove` so out-of-line struct moves and slice copies are preserved.
    LibcMemcpy,
    /// Out-of-image libc `memset` (`X0=dest, X1=byte, X2=n -> X0`); helper IR emits `@llvm.memset`
    /// (required so hashbrown initializes empty control bytes to `0xFF`).
    LibcMemset,
    /// Out-of-image libc `snprintf` / `vsnprintf` / `_chk` (`X0=buf, X1=maxlen, X4=fmt, X5=arg` on
    /// AArch64); helper IR implements the `"%d"` non-negative `i32` fast path and no-ops others.
    LibcSnprintf,
    /// Server-entry-point (e.g. `AzApp_run`). Should never appear in
    /// a lifted body; if it does, the helper IR should trap loudly.
    NeverLift,
}

impl FnClass {
    /// Whether the transitive lifter should walk this symbol's
    /// own bl targets.
    pub fn is_recursable(self) -> bool {
        matches!(self, FnClass::Recursable)
    }

    /// Returns whether this symbol is a bump-allocator hook (intercepted so indirect Drop glue
    /// calls receive dispatcher `switch` cases).
    pub fn is_bump_alloc(self) -> bool {
        matches!(self, FnClass::BumpAlloc | FnClass::BumpAllocWinHeap)
    }

    /// Returns whether this symbol ships as its own per-fn wasm shard (stops recursive lifting
    /// and emits an env-import for `sub_<hex>`).
    pub fn is_boundary_import(self) -> bool {
        matches!(self, FnClass::BoundaryImport)
    }
}

#[derive(Debug, Clone)]
pub struct SymbolEntry {
    /// Canonical name (de-underscored `_Az...` -> `Az...` on macOS to match `dladdr`, or
    /// `dladdr` output for local symbols).
    pub canonical_name: String,
    /// Real entry-point address in this process, post-PLT-chase.
    pub canonical_addr: usize,
    /// Rebased address (`image_synth_base + (canonical_addr - image_native_min)`) keeping lifted
    /// `i32.const` / ARM64 `adrp+ldr` targets inside a low wasm linear-memory band instead of
    /// post-ASLR ~200 MiB addresses (past wasm's 16 MiB initial memory), while preserving intra-image
    /// PC-relative distances. Defaults to `canonical_addr` until [`SymbolTable::assign_synthetic_addresses`].
    pub synthetic_addr: usize,
    /// Symbol size in bytes from `(next_symbol_addr - this_symbol_addr)` within its section (`>= 0`).
    pub size: usize,
    /// Live code bytes for `Function` / `Stub` entries (`__TEXT` slice), or `None` for `Data`.
    ///
    /// SAFETY note: `'static` assumes loaded images remain mapped for the process lifetime (no `dlclose`).
    pub bytes: Option<&'static [u8]>,
    pub kind: SymKind,
    pub classification: FnClass,
}

#[derive(Debug)]
pub struct SymbolTable {
    by_addr: BTreeMap<usize, SymbolEntry>,
    by_name: HashMap<String, usize>,
    /// Maps `stub_addr -> canonical_addr` (identity for non-stubs so `resolve` chases uniformly).
    chain: HashMap<usize, usize>,
    /// Per-image rebasing records driving [`assign_synthetic_addresses`] and
    /// `transpiler_remill::inject_user_binary_data_segments`.
    image_rebases: Vec<ImageRebase>,
    /// Maps `stub_addr_synth -> canonical_addr_synth` in synthetic space.
    synth_chain: HashMap<usize, usize>,
    /// Backing file bytes kept alive for loaded images so re-parsing avoids disk reads.
    #[allow(dead_code)]
    image_bytes: Vec<Vec<u8>>,
    /// macOS thread-local geometry per image (`AZ_TLV_MAGIC_PC` -> `tls_base + descriptor.offset`
    /// in single-threaded wasm; see `transpiler_remill.rs`).
    tlv_regions: Vec<TlvRegion>,
    /// Canonical names shared by multiple canonical addresses (duplicate monomorphizations);
    /// see [`Self::name_is_ambiguous`].
    ambiguous_names: HashSet<String>,
}

/// Live slid `__DATA.__thread_vars` and `__thread_data` geometry for an image (`__thread_bss`
/// follows contiguously and maps to wasm's zero-initialized memory).
#[derive(Debug, Clone, Copy)]
pub struct TlvRegion {
    /// Live start of `__thread_vars` (array of 24-byte descriptors
    /// `{thunk, key, offset}`).
    pub vars_start: usize,
    /// Byte size of `__thread_vars`.
    pub vars_size: usize,
    /// Live start of `__thread_data` (the TLS initial image; descriptor
    /// offsets are relative to this).
    pub tls_base: usize,
    /// Byte size of `__thread_data` (initialized TLS bytes to mirror).
    pub tls_data_size: usize,
}

/// Per-image native<->synthetic mapping for `--address` rebasing and data-section mirroring.
#[derive(Debug, Clone)]
pub struct ImageRebase {
    /// Image's lowest live address excluding `__PAGEZERO` (typically `__TEXT` `vmaddr + slide`).
    pub native_base: usize,
    /// One past the image's highest live address, bounding the rebased synthetic range.
    pub native_end: usize,
    /// Per-image synthetic base (`synth_base + (canonical_addr - native_base)`), assigned
    /// monotonically to prevent collisions.
    pub synth_base: usize,
    /// Display path of the image (for diagnostics).
    pub path: String,
}

/// Error returned by `SymbolTable::build_from_loaded_image` with a short filterable `stage`
/// (`"dyld"`, `"parse"`, `"symtab"`, ...).
#[derive(Debug)]
pub struct BuildError {
    pub stage: &'static str,
    pub message: String,
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SymbolTable [{}]: {}", self.stage, self.message)
    }
}
impl std::error::Error for BuildError {}

impl SymbolTable {
    /// Looks up the entry at `addr` without chasing PLT stubs (`kind = Stub { target }` for stubs).
    pub fn lookup(&self, addr: usize) -> Option<&SymbolEntry> {
        self.by_addr.get(&addr)
    }

    /// Resolves `addr` by chasing up to 4 stub hops to the final target entry.
    pub fn resolve(&self, addr: usize) -> Option<&SymbolEntry> {
        let mut cur = addr;
        for _ in 0..4 {
            let next = *self.chain.get(&cur).unwrap_or(&cur);
            if next == cur {
                break;
            }
            cur = next;
        }
        self.by_addr.get(&cur)
    }

    /// Canonical (post-chain) name for an address. Returns `None`
    /// when neither `addr` nor any chain target is registered.
    pub fn canonical_name_for(&self, addr: usize) -> Option<&str> {
        self.resolve(addr).map(|e| e.canonical_name.as_str())
    }

    /// Returns the resolved canonical address for `addr` (chasing stubs), or `None` if unknown.
    pub fn canonical_addr_for(&self, addr: usize) -> Option<usize> {
        self.resolve(addr).map(|e| e.canonical_addr)
    }

    pub fn by_name(&self, name: &str) -> Option<&SymbolEntry> {
        let addr = *self.by_name.get(name)?;
        self.by_addr.get(&addr)
    }

    /// Whether `name` is carried by more than one canonical address
    /// (duplicate monomorphizations). `by_name` answers arbitrarily for
    /// these, so name-based identities must not be minted for them.
    pub fn name_is_ambiguous(&self, name: &str) -> bool {
        self.ambiguous_names.contains(name)
    }

    /// Returns the nearest symbol at or below `addr` for `<neighbor>+offset` relocation
    /// fingerprinting (callers bound the offset).
    pub fn nearest_below(&self, addr: usize) -> Option<&SymbolEntry> {
        self.by_addr.range(..=addr).next_back().map(|(_, e)| e)
    }

    /// Total number of entries (sum of Function + Stub + Data kinds).
    pub fn len(&self) -> usize {
        self.by_addr.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_addr.is_empty()
    }

    /// Iterate entries by ascending address. Useful for diagnostics.
    pub fn iter(&self) -> impl Iterator<Item = (&usize, &SymbolEntry)> {
        self.by_addr.iter()
    }

    /// Enumerates loaded `__TEXT.__cstring`, `__TEXT.__const`, `__DATA.__data`, and
    /// `__DATA.__const` segments whose 32-bit truncated runtime address fits within
    /// `wasm_offset_limit` (below relocated stacks in `relocate_stack_if_non_mini`), deduped by
    /// `(wasm_offset, content)` so mini-wasm literal loads find low-32 native addresses.
    #[allow(dead_code)]
    pub fn enumerate_low32_data_for_wasm(wasm_offset_limit: u32) -> Vec<(u32, Vec<u8>)> {
        let mut out: Vec<(u32, Vec<u8>)> = Vec::new();
        let images = match enumerate_loaded_images() {
            Ok(v) => v,
            Err(e) => {
                eprintln!("[symbol_table] enumerate_low32 failed: {}", e);
                return out;
            }
        };
        // Largest single segment we'll mirror. Keeps a malformed image
        // from blowing up the data-segment count.
        const PER_SECTION_LIMIT: usize = 64 * 1024;
        for img in &images {
            let parsed = match goblin::Object::parse(&img.bytes) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let sections = match parsed {
                goblin::Object::Mach(goblin::mach::Mach::Binary(macho)) => {
                    collect_macho_low32_sections(&macho, &img.bytes, img.slide, wasm_offset_limit)
                }
                goblin::Object::Mach(goblin::mach::Mach::Fat(fat)) => {
                    match pick_fat_slice(&fat, &img.bytes) {
                        Ok(Some(macho)) => collect_macho_low32_sections(
                            &macho,
                            &img.bytes,
                            img.slide,
                            wasm_offset_limit,
                        ),
                        _ => Vec::new(),
                    }
                }
                goblin::Object::Elf(elf) => {
                    collect_elf_low32_sections(&elf, &img.bytes, img.slide, wasm_offset_limit)
                }
                _ => Vec::new(),
            };
            for (off, sz) in sections {
                if sz == 0 || sz > PER_SECTION_LIMIT as u64 {
                    continue;
                }
                let live_addr = (off as usize).wrapping_add(img.slide);
                let truncated = (live_addr as u64) & 0xFFFF_FFFF;
                if truncated == 0 || truncated.saturating_add(sz) > wasm_offset_limit as u64 {
                    continue;
                }
                // Read the live bytes at runtime. SAFETY: the loader
                // mapped these segments and they stay mapped for the
                // process lifetime.
                let bytes = unsafe {
                    core::slice::from_raw_parts(live_addr as *const u8, sz as usize).to_vec()
                };
                out.push((truncated as u32, bytes));
            }
        }
        // Dedup by exact (offset, content) so identical sections from
        // multiple images don't bloat mini.wasm.
        out.sort_by_key(|(off, _)| *off);
        out.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
        out
    }

    /// Builds the `SymbolTable` across all loaded process images, classifying `Az*` symbols from
    /// `api` (`shards` = `WebLiftSettings::shards`, see [`ApiClasses`]) and remaining symbols via `classify_by_name`.
    pub fn build_from_loaded_image(
        api: &ApiClassification,
        shards: bool,
    ) -> Result<Self, BuildError> {
        let images = enumerate_loaded_images()?;
        if images.is_empty() {
            return Err(BuildError {
                stage: "dyld",
                message: "no loaded images discovered".into(),
            });
        }

        let api_class_by_name = ApiClasses {
            by_name: api.functions.iter().map(|(n, c)| (n.clone(), *c)).collect(),
            shards,
        };

        let mut by_addr: BTreeMap<usize, SymbolEntry> = BTreeMap::new();
        let mut by_name: HashMap<String, usize> = HashMap::new();
        let mut chain: HashMap<usize, usize> = HashMap::new();
        let mut image_bytes: Vec<Vec<u8>> = Vec::with_capacity(images.len());
        let mut tlv_regions: Vec<TlvRegion> = Vec::new();

        for LoadedImage { path, slide, bytes } in images {
            // Defensive: bytes empty (file unreadable) → skip silently.
            if bytes.is_empty() {
                image_bytes.push(bytes);
                continue;
            }
            let parsed = match goblin::Object::parse(&bytes) {
                Ok(obj) => obj,
                Err(e) => {
                    eprintln!(
                        "[symbol_table] skipping {}: parse error: {}",
                        path.display(),
                        e
                    );
                    image_bytes.push(bytes);
                    continue;
                }
            };
            match parsed {
                goblin::Object::Mach(goblin::mach::Mach::Binary(macho)) => {
                    ingest_macho(
                        &macho,
                        &bytes,
                        slide,
                        &api_class_by_name,
                        &mut by_addr,
                        &mut by_name,
                        &mut chain,
                    )?;
                    tlv_regions.extend(collect_macho_tlv_regions(&macho, &bytes, slide, &path));
                }
                goblin::Object::Mach(goblin::mach::Mach::Fat(fat)) => {
                    // Fat archive: pick the first slice matching the host arch when parsing universal binaries.
                    if let Ok(Some(macho)) = pick_fat_slice(&fat, &bytes) {
                        ingest_macho(
                            &macho,
                            &bytes,
                            slide,
                            &api_class_by_name,
                            &mut by_addr,
                            &mut by_name,
                            &mut chain,
                        )?;
                        tlv_regions.extend(collect_macho_tlv_regions(&macho, &bytes, slide, &path));
                    }
                }
                goblin::Object::Elf(elf) => {
                    ingest_elf(
                        &elf,
                        &bytes,
                        slide,
                        &api_class_by_name,
                        &mut by_addr,
                        &mut by_name,
                        &mut chain,
                    )?;
                }
                #[cfg(target_os = "windows")]
                goblin::Object::PE(pe) => {
                    ingest_pe(
                        &pe,
                        &bytes,
                        slide,
                        &path,
                        &api_class_by_name,
                        &mut by_addr,
                        &mut by_name,
                        &mut chain,
                    )?;
                    // Windows TLS uses TlsGetValue imports / _tls_index rather than Mach-O __thread_vars.
                }
                _ => {
                    // Unknown / foreign-OS object — fall through.
                }
            }
            image_bytes.push(bytes);
        }

        // Ensure every address has at least a self-chain so resolve() behavior is uniform.
        for addr in by_addr.keys().copied().collect::<Vec<_>>() {
            chain.entry(addr).or_insert(addr);
        }

        // Track names shared by multiple canonical addresses (non-ICF monomorphizations) so the
        // relocation cache rejects ambiguous name-based lookups.
        let mut first_addr: HashMap<&str, usize> = HashMap::new();
        let mut ambiguous_names: HashSet<String> = HashSet::new();
        for e in by_addr.values() {
            match first_addr.entry(e.canonical_name.as_str()) {
                std::collections::hash_map::Entry::Occupied(o) => {
                    if *o.get() != e.canonical_addr {
                        ambiguous_names.insert(e.canonical_name.clone());
                    }
                }
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert(e.canonical_addr);
                }
            }
        }
        drop(first_addr);

        let mut table = SymbolTable {
            by_addr,
            by_name,
            chain,
            image_rebases: Vec::new(),
            synth_chain: HashMap::new(),
            image_bytes,
            tlv_regions,
            ambiguous_names,
        };

        // Assign per-image synthetic bases so lifted adrp+ldr targets stay in low wasm memory.
        table.assign_synthetic_addresses();

        Ok(table)
    }

    /// Assigns each loaded image a monotonic `synth_base` and sets `entry.synthetic_addr =
    /// synth_base + (canonical_addr - image_native_min)` while preserving intra-image PC-relative
    /// distances for `bl`/`adrp` lifts at `--address=synthetic_addr`.
    ///
    /// Layout: `0x0..0x10000` reserved for relocated callback stacks (`relocate_stack_if_non_mini`),
    /// runtime fixed slots below 1 MiB, images starting at `0x100000+` aligned to 1 MiB.
    fn assign_synthetic_addresses(&mut self) {
        // Pass 1: derive per-image native min/max by re-parsing the
        // image bytes via goblin.
        let mut rebases: Vec<ImageRebase> = Vec::new();
        let images = enumerate_loaded_images().unwrap_or_default();
        for img in &images {
            if img.bytes.is_empty() {
                continue;
            }
            let parsed = match goblin::Object::parse(&img.bytes) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let (native_min_off, native_max_off) = match parsed {
                goblin::Object::Mach(goblin::mach::Mach::Binary(macho)) => {
                    macho_image_text_data_range(&macho, &img.bytes)
                }
                goblin::Object::Mach(goblin::mach::Mach::Fat(fat)) => {
                    match pick_fat_slice(&fat, &img.bytes) {
                        Ok(Some(macho)) => macho_image_text_data_range(&macho, &img.bytes),
                        _ => (0, 0),
                    }
                }
                goblin::Object::Elf(elf) => elf_image_text_data_range(&elf, &img.bytes),
                goblin::Object::PE(pe) => pe_image_text_data_range(&pe),
                _ => (0, 0),
            };
            if native_min_off == 0 && native_max_off == 0 {
                continue;
            }
            let native_base = native_min_off.wrapping_add(img.slide);
            let native_end = native_max_off.wrapping_add(img.slide);
            rebases.push(ImageRebase {
                native_base,
                native_end,
                synth_base: 0, // filled below
                path: img.path.display().to_string(),
            });
        }

        // Pass 2: sort by native_base + assign synthetic bases in
        // ascending order with 1 MiB rounding so different images
        // sit in separate megabyte-aligned bands.
        rebases.sort_by_key(|r| r.native_base);
        // Start above the runtime's fixed low region (< 1 MiB: bump cursor at 0x40020,
        // NeverLift at 0x40048, dispatcher/missing-block slots at 0x400FC/0x40158/0x40160/0x40900,
        // and the C stack) so mirrored image data does not overwrite them.
        const FIRST_SYNTH_BASE: usize = 0x10_0000; // 1 MiB -- past the runtime region
        const SYNTH_ALIGN: usize = 0x10_0000; // 1 MiB
        let mut next_synth = FIRST_SYNTH_BASE;
        for r in &mut rebases {
            r.synth_base = next_synth;
            let span = r.native_end.saturating_sub(r.native_base);
            // Round up to next 1 MiB boundary so the next image base stays aligned.
            let aligned_span = (span + (SYNTH_ALIGN - 1)) & !(SYNTH_ALIGN - 1);
            next_synth = next_synth.saturating_add(aligned_span.max(SYNTH_ALIGN));
        }

        // Pass 3: compute `synthetic_addr` from each entry's `by_addr` key (actual memory
        // location, not `canonical_addr`, because PLT stubs live in the caller's image);
        // out-of-image entries keep `synthetic_addr = canonical_addr`.
        for (native_loc, entry) in self.by_addr.iter_mut() {
            for r in &rebases {
                if *native_loc >= r.native_base && *native_loc < r.native_end {
                    entry.synthetic_addr = r.synth_base.wrapping_add(*native_loc - r.native_base);
                    break;
                }
            }
        }

        // Pass 3.5: force out-of-image symbols (resolved via PLT-chase/dlsym outside tracked
        // `image_rebases` ranges) to `Leaf` so they become typed extern stubs rather than lifting
        // unmirrored native pointers, while preserving special-cased runtime/libc helper classes.
        let in_tracked = |addr: usize| -> bool {
            rebases
                .iter()
                .any(|r| addr >= r.native_base && addr < r.native_end)
        };
        let mut overridden = 0usize;
        for entry in self.by_addr.values_mut() {
            if matches!(
                entry.classification,
                FnClass::Leaf
                    | FnClass::BumpAlloc
                    | FnClass::BumpRealloc
                    | FnClass::BumpDealloc
                    | FnClass::CallIndirect
                    | FnClass::CallIndirectLayout4
                    | FnClass::ResolveCallback
                    | FnClass::HostRequest
                    | FnClass::HashmapRandomKeys
                    | FnClass::EnvVarOs
                    | FnClass::ChkStk
                    | FnClass::NeverLift
                    // Out-of-image symbol with a synthetic `@llvm.memmove` helper body.
                    | FnClass::LibcMemcpy
                    // Out-of-image symbol with a synthetic `@llvm.memset` helper body.
                    | FnClass::LibcMemset
                    // Out-of-image symbol with a synthetic `"%d"` formatter helper body.
                    | FnClass::LibcSnprintf
            ) {
                continue;
            }
            if !in_tracked(entry.canonical_addr) {
                entry.classification = FnClass::Leaf;
                overridden += 1;
            }
        }
        eprintln!(
            "[symbol_table] M10-A1: forced Leaf on {} symbols whose canonical_addr falls outside \
             tracked image ranges",
            overridden,
        );

        // Pass 4: build the synth-keyed chain mirroring `chain`.
        let synth_of = |addr: usize| -> usize {
            self.by_addr
                .get(&addr)
                .map(|e| e.synthetic_addr)
                .unwrap_or(addr)
        };
        let synth_chain: HashMap<usize, usize> = self
            .chain
            .iter()
            .map(|(stub_native, canon_native)| (synth_of(*stub_native), synth_of(*canon_native)))
            .collect();

        eprintln!(
            "[symbol_table] M9-review: assigned synthetic addresses for {} images, {} symbols \
             rebased (total span {} MiB)",
            rebases.len(),
            self.by_addr.len(),
            next_synth / (1024 * 1024),
        );
        for r in &rebases {
            let span_mib = (r.native_end - r.native_base) / (1024 * 1024);
            eprintln!(
                "[symbol_table]   {} → synth_base=0x{:x}, native=[0x{:x}..0x{:x}] (~{} MiB)",
                r.path, r.synth_base, r.native_base, r.native_end, span_mib,
            );
        }

        self.image_rebases = rebases;
        self.synth_chain = synth_chain;
    }

    /// Per-image rebase records used by `transpiler_remill::inject_user_binary_data_segments`
    /// to compute synthetic offsets for mirrored data segments.
    pub fn image_rebases(&self) -> &[ImageRebase] {
        &self.image_rebases
    }

    /// Synthetic-space stub-chain lookup mirroring [`resolve`] for rewriting `sub_<synth_hex>` symbols.
    pub fn resolve_synth(&self, synth_addr: usize) -> Option<usize> {
        let mut cur = synth_addr;
        for _ in 0..4 {
            let next = *self.synth_chain.get(&cur).unwrap_or(&cur);
            if next == cur {
                break;
            }
            cur = next;
        }
        Some(cur)
    }

    /// Linear lookup by `synthetic_addr` (used during helper-IR emission per branch extern).
    pub fn lookup_by_synth(&self, synth_addr: usize) -> Option<&SymbolEntry> {
        self.by_addr
            .values()
            .find(|e| e.synthetic_addr == synth_addr)
    }

    /// Translates an arbitrary native address into synthetic space using [`image_rebases`],
    /// returning `None` outside tracked images. Used server-side to translate captured native data
    /// pointers (e.g., `_MyDataModel_RttiTypeId`) to match lifted `adrp+add` synthetic addresses.
    pub fn native_to_synth(&self, native_addr: usize) -> Option<usize> {
        for r in &self.image_rebases {
            if native_addr >= r.native_base && native_addr < r.native_end {
                return Some(r.synth_base.wrapping_add(native_addr - r.native_base));
            }
        }
        None
    }

    /// Synthesizes a `Recursable` entry for an unsymboled in-image call target at `synth_addr`
    /// (covering LTO-outlined/internalized functions missing from Windows PDBs), bounded by the
    /// gap to the next symbol (capped at 64 KiB). Returns `None` outside tracked images.
    pub fn synthesize_text_entry(&self, synth_addr: usize) -> Option<SymbolEntry> {
        let r = self.image_rebases.iter().find(|r| {
            let synth_end = r.synth_base.wrapping_add(r.native_end - r.native_base);
            synth_addr >= r.synth_base && synth_addr < synth_end
        })?;
        let native = r.native_base.wrapping_add(synth_addr - r.synth_base);
        let next_addr = self.by_addr.range((native + 1)..).next().map(|(a, _)| *a);
        let size = match next_addr {
            Some(n) => n.saturating_sub(native).min(0x10000),
            None => r.native_end.saturating_sub(native).min(0x10000),
        };
        if size == 0 {
            return None;
        }
        // SAFETY: `native` is inside the loaded image's live mapping (mapped for
        // the process lifetime); `size` is bounded by the next symbol / image end.
        let bytes = unsafe { std::slice::from_raw_parts(native as *const u8, size) };
        Some(SymbolEntry {
            canonical_name: format!("sub_{:x}", synth_addr),
            canonical_addr: native,
            synthetic_addr: synth_addr,
            size,
            bytes: Some(bytes),
            kind: SymKind::Function,
            classification: FnClass::Recursable,
        })
    }

    /// Returns `Recursable` entries whose canonical name contains all `must_contain` substrings
    /// (used to seed targets called via function pointers stored in mirrored data).
    pub fn find_recursable_by_name(&self, must_contain: &[&str]) -> Vec<(String, usize, usize)> {
        self.by_addr
            .values()
            .filter(|e| {
                e.classification.is_recursable()
                    && must_contain.iter().all(|p| e.canonical_name.contains(p))
            })
            .map(|e| (e.canonical_name.clone(), e.canonical_addr, e.size))
            .collect()
    }

    /// Returns whether `addr` lies inside any tracked image's synthetic span (`[synth_base,
    /// synth_base + image_len)`), rejecting native-truncated indirect-call aliases that collide.
    pub fn is_synth_in_image_span(&self, addr: usize) -> bool {
        for r in &self.image_rebases {
            let len = r.native_end.saturating_sub(r.native_base);
            if addr >= r.synth_base && addr < r.synth_base.wrapping_add(len) {
                return true;
            }
        }
        false
    }

    /// Live-address TLV geometry for every loaded image containing thread-locals.
    pub fn tlv_regions(&self) -> &[TlvRegion] {
        &self.tlv_regions
    }

    /// Returns whether `live_addr` is the thunk slot (offset 0 of a 24-byte descriptor) in
    /// `__thread_vars`, which the data mirror rewrites to `AZ_TLV_MAGIC_PC`.
    pub fn is_tlv_thunk_slot(&self, live_addr: usize) -> bool {
        for r in &self.tlv_regions {
            if live_addr >= r.vars_start
                && live_addr < r.vars_start + r.vars_size
                && (live_addr - r.vars_start) % 24 == 0
            {
                return true;
            }
        }
        false
    }

    /// Synthetic address of `__thread_data` for the primary lifted image (`None` if no TLS).
    /// Keeps TLV base + offset arithmetic in synthetic address space alongside rebased `adrp` pages.
    pub fn tlv_tls_base_synth(&self) -> Option<u32> {
        let r = self.tlv_regions.first()?;
        self.native_to_synth(r.tls_base).map(|s| s as u32)
    }
}

// ── Image enumeration ───────────────────────────────────────────────

struct LoadedImage {
    path: PathBuf,
    /// ASLR slide for this image (live_addr = file_addr + slide).
    slide: usize,
    /// File contents (read once at table-build time). Kept on
    /// `SymbolTable` so we can re-parse for future extensions
    /// without re-reading disk.
    bytes: Vec<u8>,
}

#[cfg(target_os = "macos")]
fn enumerate_loaded_images() -> Result<Vec<LoadedImage>, BuildError> {
    extern "C" {
        fn _dyld_image_count() -> u32;
        fn _dyld_get_image_name(image_index: u32) -> *const core::ffi::c_char;
        fn _dyld_get_image_vmaddr_slide(image_index: u32) -> isize;
    }
    let mut out = Vec::new();
    unsafe {
        let n = _dyld_image_count();
        for i in 0..n {
            let name_ptr = _dyld_get_image_name(i);
            if name_ptr.is_null() {
                continue;
            }
            let Ok(name) = core::ffi::CStr::from_ptr(name_ptr).to_str() else {
                continue;
            };
            let path = PathBuf::from(name);
            // Skip macOS dyld shared-cache system dylibs to keep startup fast.
            if is_system_image(&path) {
                continue;
            }
            let slide = _dyld_get_image_vmaddr_slide(i) as usize;
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!(
                        "[symbol_table] skipping {}: read error: {}",
                        path.display(),
                        e
                    );
                    continue;
                }
            };
            out.push(LoadedImage { path, slide, bytes });
        }
    }
    Ok(out)
}

#[cfg(target_os = "linux")]
fn enumerate_loaded_images() -> Result<Vec<LoadedImage>, BuildError> {
    use std::os::raw::{c_char, c_int, c_void};

    #[repr(C)]
    struct DlPhdrInfo {
        dlpi_addr: usize,
        dlpi_name: *const c_char,
        dlpi_phdr: *const c_void,
        dlpi_phnum: u16,
        // Trailing fields exist on newer glibc but we don't need them.
    }
    extern "C" {
        fn dl_iterate_phdr(
            callback: extern "C" fn(*mut DlPhdrInfo, usize, *mut c_void) -> c_int,
            data: *mut c_void,
        ) -> c_int;
    }
    extern "C" fn cb(info: *mut DlPhdrInfo, _size: usize, data: *mut c_void) -> c_int {
        unsafe {
            let images = &mut *(data as *mut Vec<LoadedImage>);
            if info.is_null() {
                return 0;
            }
            let info = &*info;
            if info.dlpi_name.is_null() {
                return 0;
            }
            let Ok(name) = core::ffi::CStr::from_ptr(info.dlpi_name).to_str() else {
                return 0;
            };
            // Empty name = the main executable. dl_iterate_phdr passes
            // the executable as the first entry with an empty name.
            let path = if name.is_empty() {
                match std::env::current_exe() {
                    Ok(p) => p,
                    Err(_) => return 0,
                }
            } else {
                PathBuf::from(name)
            };
            if is_system_image(&path) {
                return 0;
            }
            let slide = info.dlpi_addr;
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                Err(_) => return 0,
            };
            images.push(LoadedImage { path, slide, bytes });
        }
        0
    }
    let mut images: Vec<LoadedImage> = Vec::new();
    unsafe {
        let raw = &mut images as *mut _ as *mut std::os::raw::c_void;
        dl_iterate_phdr(cb, raw);
    }
    Ok(images)
}

/// Windows: enumerates loaded modules via `K32EnumProcessModules`, computing `slide =
/// actual_module_base - preferred_image_base` so `live_addr = file_pref_va + slide` matches
/// the Mach-O/ELF convention under ASLR.
#[cfg(target_os = "windows")]
fn enumerate_loaded_images() -> Result<Vec<LoadedImage>, BuildError> {
    use std::os::windows::ffi::OsStringExt;
    type Hmodule = *mut core::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
        fn K32EnumProcessModules(
            process: *mut core::ffi::c_void,
            modules: *mut Hmodule,
            cb: u32,
            needed: *mut u32,
        ) -> i32;
        fn GetModuleFileNameW(module: Hmodule, filename: *mut u16, size: u32) -> u32;
    }

    let mut modules: Vec<Hmodule> = vec![core::ptr::null_mut(); 1024];
    let mut needed: u32 = 0;
    let ok = unsafe {
        K32EnumProcessModules(
            GetCurrentProcess(),
            modules.as_mut_ptr(),
            (modules.len() * core::mem::size_of::<Hmodule>()) as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(BuildError {
            stage: "EnumProcessModules",
            message: "K32EnumProcessModules failed".into(),
        });
    }
    let count = (needed as usize / core::mem::size_of::<Hmodule>()).min(modules.len());
    let mut out = Vec::new();
    for &module in &modules[..count] {
        if module.is_null() {
            continue;
        }
        let mut buf = [0u16; 1024];
        let len = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) };
        if len == 0 {
            continue;
        }
        let path = PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize]));
        if is_system_image(&path) {
            continue;
        }
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!(
                    "[symbol_table] skipping {}: read error: {}",
                    path.display(),
                    e
                );
                continue;
            }
        };
        // slide = actual base − preferred ImageBase, so that
        // `pref_va + slide == live_va` matches the shared convention.
        let preferred = match goblin::pe::PE::parse(&bytes) {
            Ok(pe) => pe.image_base as usize,
            Err(_) => {
                continue;
            }
        };
        let slide = (module as usize).wrapping_sub(preferred);
        out.push(LoadedImage { path, slide, bytes });
    }
    Ok(out)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn enumerate_loaded_images() -> Result<Vec<LoadedImage>, BuildError> {
    Err(BuildError {
        stage: "platform",
        message: "SymbolTable not implemented for this OS yet".into(),
    })
}

/// Filters out system and shared-cache images that are never lifted to keep startup fast (<100 ms).
fn is_system_image(path: &std::path::Path) -> bool {
    let s = path.to_string_lossy();
    // Skip %SystemRoot% DLLs; imports targeting them remain named via each image's IAT.
    #[cfg(target_os = "windows")]
    {
        let lower = s.to_ascii_lowercase();
        if lower.contains(":\\windows\\") || lower.contains(":/windows/") {
            return true;
        }
    }
    s.starts_with("/usr/lib/")
        || s.starts_with("/System/Library/")
        || s.starts_with("/Library/Apple/")
        // Skip macOS dyld shared-cache pseudo-paths (bytes live in the shared cache, not on disk).
        || s.contains("/dyld")
        // Linux equivalents: glibc, ld-linux, vDSO.
        || s.starts_with("/lib/")
        || s.starts_with("/lib64/")
        || s.contains("linux-vdso")
        || s.contains("ld-linux")
}

// PE / PDB ingestion (Windows)
// PE binaries lack an internal symbol table, so internal names come from the PDB (degrades to
// exports-only with a warning if missing). Loader-bound IAT entries synthesize named `SymbolEntry`
// targets so `classify_for_name` recognizes imports (`memcpy`/`memset`/...) and terminates thunks.

/// Per-image IAT slot mapping `[rip+disp]` `slot_live` to the import name and loader-resolved target.
#[cfg(target_os = "windows")]
struct PeIatSlot {
    slot_live: usize,
    target_live: usize,
    name: String,
}

#[cfg(target_os = "windows")]
fn ingest_pe(
    pe: &goblin::pe::PE<'_>,
    file_bytes: &[u8],
    slide: usize,
    path: &std::path::Path,
    api: &ApiClasses,
    by_addr: &mut BTreeMap<usize, SymbolEntry>,
    by_name: &mut HashMap<String, usize>,
    chain: &mut HashMap<usize, usize>,
) -> Result<(), BuildError> {
    const IMAGE_SCN_CNT_CODE: u32 = 0x0000_0020;
    let image_base = pe.image_base as usize;
    let live_base = image_base.wrapping_add(slide);

    // 1) .text range in file-preferred-VA space (so the next-addr size trick mirrors ingest_macho
    //    exactly).
    let mut text_section: Option<(usize, usize)> = None;
    for s in &pe.sections {
        let name = s.name().unwrap_or("");
        if name == ".text"
            || (text_section.is_none() && (s.characteristics & IMAGE_SCN_CNT_CODE) != 0)
        {
            let start = image_base + s.virtual_address as usize;
            let size = s.virtual_size as usize;
            if name == ".text" {
                text_section = Some((start, size));
                break;
            }
            text_section = Some((start, size));
        }
    }
    let Some((text_start, text_size)) = text_section else {
        return Ok(()); // resource-only image — skip
    };
    let text_end = text_start + text_size;

    // 2) Defined symbols: PDB publics (mangled `_ZN…` link names — the names classify_for_name keys
    //    on) + module-stream procs (cover LTO-internalized locals; display-style names). Fallback:
    //    export table only.
    let mut defined: Vec<(String, usize)> = Vec::new();
    let pdb_result = read_pdb_function_symbols(pe, path, image_base, &mut defined);
    if let Err(msg) = pdb_result {
        eprintln!(
            "[symbol_table] WARNING: no PDB symbols for {} ({}) — falling back to EXPORTS ONLY. \
             Internal fns will classify by default rules and the lift WILL mis-stub them \
             (compendium A1). Build with debuginfo to fix.",
            path.display(),
            msg
        );
    }
    for e in &pe.exports {
        if let (Some(name), rva) = (e.name, e.rva) {
            if rva != 0 {
                defined.push((name.to_string(), image_base + rva));
            }
        }
    }

    // Sort + dedup by addr, preferring public C names over mangled
    // internal aliases at the same address (same as ingest_macho).
    defined.sort_by(|(a_name, a_addr), (b_name, b_addr)| {
        a_addr
            .cmp(b_addr)
            .then_with(|| public_name_score(b_name).cmp(&public_name_score(a_name)))
    });
    let mut seen_addr: HashSet<usize> = HashSet::new();
    defined.retain(|(_, addr)| seen_addr.insert(*addr));

    // 3) Text symbols → SymbolEntry with live bytes + next-addr sizes.
    let text_syms: Vec<(String, usize)> = defined
        .iter()
        .filter(|(_, a)| (text_start..text_end).contains(a))
        .cloned()
        .collect();
    for (i, (raw_name, file_addr)) in text_syms.iter().enumerate() {
        let live_addr = file_addr.wrapping_add(slide);
        let next_addr = if i + 1 < text_syms.len() {
            text_syms[i + 1].1
        } else {
            text_end
        };
        let size = next_addr.saturating_sub(*file_addr);
        if size == 0 {
            continue;
        }
        // Preserve leading underscores on x64 PE link names so `_ZN...` mangled names stay intact.
        let canonical_name = raw_name.clone();
        let bytes: Option<&'static [u8]> = unsafe {
            if live_addr != 0 && size > 0 {
                Some(core::slice::from_raw_parts(live_addr as *const u8, size))
            } else {
                None
            }
        };
        let classification = classify_for_name(&canonical_name, api);
        let entry = SymbolEntry {
            canonical_name: canonical_name.clone(),
            canonical_addr: live_addr,
            synthetic_addr: live_addr, // assigned in pass 2
            size,
            bytes,
            kind: SymKind::Function,
            classification,
        };
        upsert_entry(by_addr, live_addr, entry);
        by_name.entry(canonical_name).or_insert(live_addr);
    }

    // 4) Imports: create named entries at loader-bound IAT targets for name classification and thunk resolution.
    let mut iat_slots: Vec<PeIatSlot> = Vec::new();
    for imp in &pe.imports {
        let slot_live = live_base.wrapping_add(imp.rva);
        let target_live = unsafe { core::ptr::read_unaligned(slot_live as *const u64) } as usize;
        if target_live < 0x1_0000 {
            continue; // unbound/garbage slot — skip defensively
        }
        let name = imp.name.to_string();
        let entry = SymbolEntry {
            canonical_name: name.clone(),
            canonical_addr: target_live,
            synthetic_addr: target_live,
            size: 0,
            bytes: None,
            kind: SymKind::Function,
            classification: classify_for_name(&name, api),
        };
        // or-insert semantics: don't clobber a real in-image symbol.
        if !by_addr.contains_key(&target_live) {
            upsert_entry(by_addr, target_live, entry);
        }
        by_name.entry(name.clone()).or_insert(target_live);
        chain.entry(target_live).or_insert(target_live);
        iat_slots.push(PeIatSlot {
            slot_live,
            target_live,
            name,
        });
    }

    // 5) Reclassify first-instruction x86 tail shims (`E9 rel32` and `FF 25 disp32` IAT thunks) as stubs.
    detect_pe_tail_shims(by_addr, chain, &iat_slots);

    Ok(())
}

/// Read function symbols out of the image's PDB into `defined` as
/// `(link_name, file_preferred_va)` pairs. Errors return a message
/// string (caller logs + degrades to exports-only).
#[cfg(target_os = "windows")]
fn read_pdb_function_symbols(
    pe: &goblin::pe::PE<'_>,
    image_path: &std::path::Path,
    image_base: usize,
    defined: &mut Vec<(String, usize)>,
) -> Result<(), String> {
    // SymbolIter / ModuleIter are fallible iterators, not std ones.
    use pdb::FallibleIterator;
    // PDB search order: embedded CodeView filename in the image directory, embedded path as-is,
    // then `<image>.pdb`.
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(cv) = pe
        .debug_data
        .as_ref()
        .and_then(|d| d.codeview_pdb70_debug_info.as_ref())
    {
        let raw = cv.filename;
        let trimmed: &[u8] = raw.split(|b| *b == 0).next().unwrap_or(raw);
        if let Ok(s) = core::str::from_utf8(trimmed) {
            if !s.is_empty() {
                let embedded = PathBuf::from(s);
                if let (Some(fname), Some(dir)) = (embedded.file_name(), image_path.parent()) {
                    candidates.push(dir.join(fname));
                }
                candidates.push(embedded);
            }
        }
    }
    candidates.push(image_path.with_extension("pdb"));

    let pdb_path = candidates
        .iter()
        .find(|p| p.exists())
        .ok_or_else(|| format!("no .pdb found (tried {:?})", candidates))?;
    let file =
        fs::File::open(pdb_path).map_err(|e| format!("open {}: {}", pdb_path.display(), e))?;
    let mut pdb =
        pdb::PDB::open(file).map_err(|e| format!("parse {}: {}", pdb_path.display(), e))?;
    let address_map = pdb
        .address_map()
        .map_err(|e| format!("address_map: {}", e))?;

    let mut n_publics = 0usize;
    let mut n_procs = 0usize;

    // Publics: linker-level symbols with mangled names.
    if let Ok(globals) = pdb.global_symbols() {
        let mut iter = globals.iter();
        while let Ok(Some(symbol)) = iter.next() {
            let Ok(data) = symbol.parse() else { continue };
            if let pdb::SymbolData::Public(p) = data {
                if !(p.code || p.function) {
                    continue;
                }
                let Some(rva) = p.offset.to_rva(&address_map) else {
                    continue;
                };
                if rva.0 == 0 {
                    continue;
                }
                defined.push((p.name.to_string().into_owned(), image_base + rva.0 as usize));
                n_publics += 1;
            }
        }
    }

    // Module procs: LTO-internalized/non-public functions with display-style names (`azul_core::...`).
    if let Ok(di) = pdb.debug_information() {
        if let Ok(mut modules) = di.modules() {
            while let Ok(Some(module)) = modules.next() {
                let Ok(Some(mi)) = pdb.module_info(&module) else {
                    continue;
                };
                let Ok(mut syms) = mi.symbols() else { continue };
                while let Ok(Some(symbol)) = syms.next() {
                    let Ok(data) = symbol.parse() else { continue };
                    if let pdb::SymbolData::Procedure(p) = data {
                        let Some(rva) = p.offset.to_rva(&address_map) else {
                            continue;
                        };
                        if rva.0 == 0 {
                            continue;
                        }
                        defined
                            .push((p.name.to_string().into_owned(), image_base + rva.0 as usize));
                        n_procs += 1;
                    }
                }
            }
        }
    }

    if n_publics == 0 && n_procs == 0 {
        return Err(format!(
            "{}: parsed but contained 0 function symbols",
            pdb_path.display()
        ));
    }
    eprintln!(
        "[symbol_table] {}: {} publics + {} procs from {}",
        image_path.display(),
        n_publics,
        n_procs,
        pdb_path.display()
    );
    Ok(())
}

/// Reclassifies `Function` entries starting with x86 tail jumps as `Stub`s:
/// `E9 rel32` -> `addr + 5 + rel32`; `FF 25 disp32` -> loader-resolved IAT slot target.
#[cfg(target_os = "windows")]
fn detect_pe_tail_shims(
    by_addr: &mut BTreeMap<usize, SymbolEntry>,
    chain: &mut HashMap<usize, usize>,
    iat_slots: &[PeIatSlot],
) {
    use std::collections::HashMap as Map;
    let slot_to_target: Map<usize, (usize, &str)> = iat_slots
        .iter()
        .map(|s| (s.slot_live, (s.target_live, s.name.as_str())))
        .collect();
    let candidates: Vec<(usize, usize)> = by_addr
        .iter()
        .filter_map(|(addr, e)| {
            if !matches!(e.kind, SymKind::Function) {
                return None;
            }
            let bytes = e.bytes?;
            if bytes.len() >= 5 && bytes[0] == 0xE9 {
                let rel = i32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
                let target = (*addr as isize).wrapping_add(5).wrapping_add(rel as isize) as usize;
                return Some((*addr, target));
            }
            if bytes.len() >= 6 && bytes[0] == 0xFF && bytes[1] == 0x25 {
                let disp = i32::from_le_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
                let slot = (*addr as isize).wrapping_add(6).wrapping_add(disp as isize) as usize;
                if let Some((target, _name)) = slot_to_target.get(&slot) {
                    return Some((*addr, *target));
                }
                return None;
            }
            None
        })
        .collect();
    for (addr, target) in candidates {
        if let Some(e) = by_addr.get_mut(&addr) {
            e.kind = SymKind::Stub { target };
            e.canonical_addr = target;
        }
        chain.insert(addr, target);
    }
}

/// PE min/max file-preferred VA across mapped sections (text + data + rdata) for synthetic rebasing.
fn pe_image_text_data_range(pe: &goblin::pe::PE<'_>) -> (usize, usize) {
    const IMAGE_SCN_MEM_DISCARDABLE: u32 = 0x0200_0000;
    let image_base = pe.image_base as usize;
    let mut min_va = usize::MAX;
    let mut max_va = 0usize;
    for s in &pe.sections {
        if s.virtual_size == 0 || (s.characteristics & IMAGE_SCN_MEM_DISCARDABLE) != 0 {
            continue;
        }
        let start = image_base + s.virtual_address as usize;
        let end = start + s.virtual_size as usize;
        min_va = min_va.min(start);
        max_va = max_va.max(end);
    }
    if min_va == usize::MAX {
        (0, 0)
    } else {
        (min_va, max_va)
    }
}

// Mach-O ingestion

pub(crate) fn pick_fat_slice<'a>(
    fat: &goblin::mach::MultiArch<'a>,
    _all_bytes: &[u8],
) -> Result<Option<goblin::mach::MachO<'a>>, BuildError> {
    // Pick the first MachO slice for on-disk universal binaries (live-loaded images are already resolved by dyld).
    for entry in fat.into_iter() {
        let Ok(entry) = entry else { continue };
        match entry {
            goblin::mach::SingleArch::MachO(m) => return Ok(Some(m)),
            goblin::mach::SingleArch::Archive(_) => continue,
        }
    }
    Ok(None)
}

fn ingest_macho(
    macho: &goblin::mach::MachO<'_>,
    file_bytes: &[u8],
    slide: usize,
    api: &ApiClasses,
    by_addr: &mut BTreeMap<usize, SymbolEntry>,
    by_name: &mut HashMap<String, usize>,
    chain: &mut HashMap<usize, usize>,
) -> Result<(), BuildError> {
    use goblin::mach::load_command::{
        CommandVariant, SIZEOF_SECTION_64, SIZEOF_SEGMENT_COMMAND_64,
    };

    // Locate `__TEXT.__text` and `__TEXT.__stubs` directly from load commands to preserve `reserved1`/`reserved2`.
    let mut text_section: Option<(usize, usize)> = None; // (file_vmaddr, size)
    let mut stubs_section: Option<MachOStubsInfo> = None;

    for lc in &macho.load_commands {
        let CommandVariant::Segment64(seg64) = &lc.command else {
            continue;
        };
        let segname = trim_macho_name(&seg64.segname);
        if segname != "__TEXT" {
            continue;
        }
        let sections_off = lc.offset + SIZEOF_SEGMENT_COMMAND_64;
        for i in 0..seg64.nsects as usize {
            let off = sections_off + i * SIZEOF_SECTION_64;
            if off + SIZEOF_SECTION_64 > file_bytes.len() {
                break;
            }
            let Some(s) = parse_section64(&file_bytes[off..off + SIZEOF_SECTION_64]) else {
                continue;
            };
            let sectname = trim_macho_name(&s.sectname);
            match sectname {
                "__text" => {
                    text_section = Some((s.addr as usize, s.size as usize));
                }
                "__stubs" => {
                    stubs_section = Some(MachOStubsInfo {
                        addr: s.addr as usize,
                        size: s.size as usize,
                        stub_size: s.reserved2 as usize,
                        indirect_start: s.reserved1 as usize,
                    });
                }
                _ => {}
            }
        }
    }

    let (text_start, text_size) = match text_section {
        Some(v) => v,
        None => return Ok(()), // image with no __text — skip
    };
    let text_end = text_start + text_size;

    // 1) Collect section-defined symbols (`N_TYPE == N_SECT`, excluding `N_STAB` debug symbols).
    let mut defined: Vec<(String, usize)> = Vec::new();
    for sym in macho.symbols() {
        let Ok((name, nlist)) = sym else { continue };
        if name.is_empty() {
            continue;
        }
        // Skip stabs (debug symbols).
        if nlist.n_type & N_STAB != 0 {
            continue;
        }
        // Defined in a section?
        if nlist.n_type & N_TYPE != N_SECT {
            continue;
        }
        let addr = nlist.n_value as usize;
        if addr == 0 {
            continue;
        }
        defined.push((name.to_string(), addr));
    }
    // Sort and dedup by address, preferring public C-ABI names (`_Az*`) over mangled aliases so
    // classification and `by_name` match `api.json`.
    defined.sort_by(|(a_name, a_addr), (b_name, b_addr)| {
        a_addr
            .cmp(b_addr)
            .then_with(|| public_name_score(b_name).cmp(&public_name_score(a_name)))
    });
    let mut seen_addr: HashSet<usize> = HashSet::new();
    defined.retain(|(_, addr)| seen_addr.insert(*addr));

    // 2) Derive sizes from adjacent `__text` addresses (non-`__text` symbols keep size 0).
    let text_syms: Vec<(String, usize)> = defined
        .iter()
        .filter(|(_, a)| (text_start..text_end).contains(a))
        .cloned()
        .collect();

    for (i, (raw_name, file_addr)) in text_syms.iter().enumerate() {
        let live_addr = file_addr + slide;
        let next_addr = if i + 1 < text_syms.len() {
            text_syms[i + 1].1
        } else {
            text_end
        };
        let size = next_addr.saturating_sub(*file_addr);
        if size == 0 {
            continue;
        }
        // De-underscore once at the symbol-table level so consumers
        // see the same name dladdr would have reported on this OS.
        // macOS prepends `_` to every C symbol in the symbol table.
        let canonical_name = strip_leading_underscore(raw_name);
        let bytes: Option<&'static [u8]> = unsafe {
            // SAFETY: live_addr/size are computed from the loaded
            // image's symbol table; __TEXT stays mapped for the
            // process lifetime; the slice is read-only.
            if live_addr != 0 && size > 0 {
                Some(core::slice::from_raw_parts(live_addr as *const u8, size))
            } else {
                None
            }
        };
        let mut classification = classify_for_name(&canonical_name, api);
        // Force `OUTLINED_FUNCTION` helpers containing SP-restoring epilogue instructions
        // (`add sp, sp, #N` or post-index `ldp ..., [sp], #N`) to `Recursable`: callers tail-jump
        // via `br Xn`, so stubbing them leaves SP unrestored. Keep name-gated to avoid shifting
        // unrelated address-sensitive lifts.
        if canonical_name.contains("OUTLINED_FUNCTION") && live_addr != 0 {
            let lim = if size > 0 { size.min(256) } else { 64 };
            if lim >= 8 {
                let b = unsafe { core::slice::from_raw_parts(live_addr as *const u8, lim) };
                let mut o = 0usize;
                while o + 4 <= lim {
                    let ins = u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
                    if (ins & 0xFFC0_03FF) == 0x9100_03FF
                        || ((ins >> 22) == 0x2A3 && ((ins >> 5) & 0x1F) == 31)
                    {
                        classification = FnClass::Recursable;
                        break;
                    }
                    o += 4;
                }
            }
        }
        let entry = SymbolEntry {
            canonical_name: canonical_name.clone(),
            canonical_addr: live_addr,
            synthetic_addr: live_addr, // assigned in pass 2
            size,
            bytes,
            kind: SymKind::Function,
            classification,
        };
        // Overwrite any placeholder entry from an earlier image's stub walk with real symtab data.
        upsert_entry(by_addr, live_addr, entry);
        by_name.entry(canonical_name).or_insert(live_addr);
    }

    // 3) Walk `__stubs` (`stub_size` bytes: 12 on arm64, 6 on x86_64) via `indirect_symtab` + `dlsym`
    //    and chain `stub_live_addr -> target_live_addr`.
    if let Some(stubs) = stubs_section {
        ingest_macho_stubs(
            macho, file_bytes, slide, stubs, api, by_addr, by_name, chain,
        )?;
    }

    // Chain arm64 bare `b imm26` tail-call shims like PLT stubs so callers lift the real target directly.
    #[cfg(target_arch = "aarch64")]
    detect_arm64_tail_shims(by_addr, chain);

    Ok(())
}

/// Reclassifies `Function` entries starting with `B imm26` as `Stub`s (`target = addr + sext(imm26) * 4`).
#[cfg(target_arch = "aarch64")]
fn detect_arm64_tail_shims(
    by_addr: &mut BTreeMap<usize, SymbolEntry>,
    chain: &mut HashMap<usize, usize>,
) {
    let candidates: Vec<(usize, usize)> = by_addr
        .iter()
        .filter_map(|(addr, e)| {
            if !matches!(e.kind, SymKind::Function) {
                return None;
            }
            let bytes = e.bytes?;
            if bytes.len() < 4 {
                return None;
            }
            let first = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            // `B imm26`: bits 31..26 == 0b000101. (`BL` is 0b100101 —
            // a regular call, not a tail call; do not match.)
            if (first >> 26) & 0x3F != 0b000101 {
                return None;
            }
            // Decode imm26 as signed 26-bit offset, in 4-byte words.
            let imm26 = (first & 0x03FF_FFFF) as i32;
            // Sign-extend 26 bits to 32, then × 4 for byte offset.
            let imm_sext = (imm26 << 6) >> 6;
            let byte_offset = (imm_sext as isize) * 4;
            let target = (*addr as isize).wrapping_add(byte_offset) as usize;
            Some((*addr, target))
        })
        .collect();
    for (addr, target) in candidates {
        if let Some(e) = by_addr.get_mut(&addr) {
            e.kind = SymKind::Stub { target };
            e.canonical_addr = target;
        }
        chain.insert(addr, target);
    }
}

#[cfg(not(target_arch = "aarch64"))]
fn detect_arm64_tail_shims(
    _by_addr: &mut BTreeMap<usize, SymbolEntry>,
    _chain: &mut HashMap<usize, usize>,
) {
}

struct MachOStubsInfo {
    addr: usize,
    size: usize,
    /// Per-stub size in bytes. macOS arm64 = 12, x86_64 = 6.
    stub_size: usize,
    /// Starting index into LC_DYSYMTAB.indirectsymoff.
    indirect_start: usize,
}

fn ingest_macho_stubs(
    macho: &goblin::mach::MachO<'_>,
    file_bytes: &[u8],
    slide: usize,
    stubs: MachOStubsInfo,
    api: &ApiClasses,
    by_addr: &mut BTreeMap<usize, SymbolEntry>,
    by_name: &mut HashMap<String, usize>,
    chain: &mut HashMap<usize, usize>,
) -> Result<(), BuildError> {
    let MachOStubsInfo {
        addr: stub_section_addr,
        size: stub_section_size,
        stub_size,
        indirect_start,
    } = stubs;
    if stub_size == 0 {
        return Ok(());
    }
    let n_stubs = stub_section_size / stub_size;

    // Locate Symtab and Dysymtab offsets from load commands for indirect stub lookups.
    let mut indirect_off: Option<usize> = None;
    let mut n_indirect: Option<usize> = None;
    let mut symtab_off: Option<usize> = None;
    let mut strtab_off: Option<usize> = None;
    let mut strtab_size: Option<usize> = None;
    for lc in &macho.load_commands {
        match &lc.command {
            goblin::mach::load_command::CommandVariant::Symtab(sym) => {
                symtab_off = Some(sym.symoff as usize);
                strtab_off = Some(sym.stroff as usize);
                strtab_size = Some(sym.strsize as usize);
            }
            goblin::mach::load_command::CommandVariant::Dysymtab(dy) => {
                indirect_off = Some(dy.indirectsymoff as usize);
                n_indirect = Some(dy.nindirectsyms as usize);
            }
            _ => {}
        }
    }
    let (
        Some(indirect_off),
        Some(n_indirect),
        Some(symtab_off),
        Some(strtab_off),
        Some(strtab_size),
    ) = (
        indirect_off,
        n_indirect,
        symtab_off,
        strtab_off,
        strtab_size,
    )
    else {
        return Ok(());
    };

    // The regular symtab entry width is sizeof(nlist_64) = 16 on
    // 64-bit Mach-O (n_strx u32, n_type u8, n_sect u8, n_desc u16,
    // n_value u64).
    const NLIST64_SIZE: usize = 16;

    for i in 0..n_stubs {
        let table_idx_off = indirect_off + (indirect_start + i) * 4;
        if table_idx_off + 4 > file_bytes.len() {
            break;
        }
        if indirect_start + i >= n_indirect {
            break;
        }
        let mut buf = [0u8; 4];
        buf.copy_from_slice(&file_bytes[table_idx_off..table_idx_off + 4]);
        let entry = u32::from_le_bytes(buf);
        // Indirect symtab entries can be the sentinel INDIRECT_SYMBOL_LOCAL
        // (0x80000000) or INDIRECT_SYMBOL_ABS (0x40000000) for
        // non-indirected stubs (rare); skip those.
        const INDIRECT_LOCAL: u32 = 0x80000000;
        const INDIRECT_ABS: u32 = 0x40000000;
        if entry & (INDIRECT_LOCAL | INDIRECT_ABS) != 0 {
            continue;
        }
        let sym_idx = entry as usize;
        let nlist_off = symtab_off + sym_idx * NLIST64_SIZE;
        if nlist_off + NLIST64_SIZE > file_bytes.len() {
            continue;
        }
        // Read n_strx (u32) at offset 0.
        let n_strx = u32::from_le_bytes([
            file_bytes[nlist_off],
            file_bytes[nlist_off + 1],
            file_bytes[nlist_off + 2],
            file_bytes[nlist_off + 3],
        ]) as usize;
        if n_strx >= strtab_size {
            continue;
        }
        let str_start = strtab_off + n_strx;
        if str_start >= file_bytes.len() {
            continue;
        }
        let name_bytes = match file_bytes[str_start..].iter().position(|&b| b == 0) {
            Some(end) => &file_bytes[str_start..str_start + end],
            None => continue,
        };
        let Ok(name) = std::str::from_utf8(name_bytes) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }

        let stub_live_addr = stub_section_addr + slide + i * stub_size;
        let canonical_name = strip_leading_underscore(name);
        // Resolve the target address via dlsym. This handles both
        // exported (most things) and lazily-resolved (rarely-used)
        // symbols correctly — dlsym does the binding for us.
        let target_addr = super::dlsym_self(&canonical_name).unwrap_or(0);
        let target_addr = if target_addr == 0 {
            // Try the underscored form as a fallback for symbols
            // dyld registers with the underscore intact.
            super::dlsym_self(name).unwrap_or(0)
        } else {
            target_addr
        };

        // Stub entry: record it under stub_live_addr with kind=Stub
        // pointing to target_addr. The chain map gets
        // stub_live_addr → target_addr so resolve() walks through.
        let stub_bytes: Option<&'static [u8]> = unsafe {
            if stub_live_addr != 0 && stub_size > 0 {
                Some(core::slice::from_raw_parts(
                    stub_live_addr as *const u8,
                    stub_size,
                ))
            } else {
                None
            }
        };
        // Stub itself: overwrite any prior entry (the symtab might
        // carry a private name for this stub, but the indirected
        // name is the canonical one for chain consumers).
        by_addr.insert(
            stub_live_addr,
            SymbolEntry {
                canonical_name: canonical_name.clone(),
                canonical_addr: if target_addr != 0 {
                    target_addr
                } else {
                    stub_live_addr
                },
                synthetic_addr: if target_addr != 0 {
                    target_addr
                } else {
                    stub_live_addr
                }, // assigned in pass 2
                size: stub_size,
                bytes: stub_bytes,
                kind: SymKind::Stub {
                    target: if target_addr != 0 {
                        target_addr
                    } else {
                        stub_live_addr
                    },
                },
                classification: classify_for_name(&canonical_name, api),
            },
        );
        // Wire the chain.
        if target_addr != 0 && target_addr != stub_live_addr {
            chain.insert(stub_live_addr, target_addr);
            // Add placeholder target entry if absent (replaced by real symtab entry when defining image is ingested).
            let placeholder = SymbolEntry {
                canonical_name: canonical_name.clone(),
                canonical_addr: target_addr,
                synthetic_addr: target_addr, // assigned in pass 2
                size: 0,
                bytes: None,
                kind: SymKind::Function,
                classification: classify_for_name(&canonical_name, api),
            };
            upsert_entry(by_addr, target_addr, placeholder);
            by_name.entry(canonical_name).or_insert(target_addr);
        }
    }

    Ok(())
}

/// Inserts or upgrades an entry when the new entry has richer metadata (larger size / code bytes);
/// preserves the existing entry on equal scores.
fn upsert_entry(by_addr: &mut BTreeMap<usize, SymbolEntry>, addr: usize, new_entry: SymbolEntry) {
    fn score(e: &SymbolEntry) -> u32 {
        let mut s = 0u32;
        if e.size > 0 {
            s += 2;
        }
        if e.bytes.is_some() {
            s += 1;
        }
        s
    }
    match by_addr.get_mut(&addr) {
        Some(existing) => {
            if score(&new_entry) > score(existing) {
                *existing = new_entry;
            }
        }
        None => {
            by_addr.insert(addr, new_entry);
        }
    }
}

// macOS Mach-O nlist N_TYPE bits.
const N_STAB: u8 = 0xe0;
const N_TYPE: u8 = 0x0e;
const N_SECT: u8 = 0x0e;

/// Trims trailing NULs from a 16-byte Mach-O segment/section name (empty string if non-UTF-8).
fn trim_macho_name(bytes: &[u8; 16]) -> &str {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[..end]).unwrap_or("")
}

/// Minimal `Section64` carrying just the fields the SymbolTable's
/// ingester reads. The full Mach-O Section64 has more fields but
/// they're not consumed here.
struct LocalSection64 {
    sectname: [u8; 16],
    addr: u64,
    size: u64,
    reserved1: u32,
    reserved2: u32,
}

/// Parses an 80-byte Mach-O `section_64` header; returns `None` if `buf` is shorter than 80 bytes.
fn parse_section64(buf: &[u8]) -> Option<LocalSection64> {
    if buf.len() < 80 {
        return None;
    }
    let mut sectname = [0u8; 16];
    sectname.copy_from_slice(&buf[0..16]);
    // segname at 16..32 — not used.
    let addr = u64::from_le_bytes(buf[32..40].try_into().ok()?);
    let size = u64::from_le_bytes(buf[40..48].try_into().ok()?);
    // offset (48..52), align (52..56), reloff (56..60), nreloc (60..64),
    // flags (64..68) — not used here.
    let reserved1 = u32::from_le_bytes(buf[68..72].try_into().ok()?);
    let reserved2 = u32::from_le_bytes(buf[72..76].try_into().ok()?);
    // reserved3 (76..80) — not used here.
    Some(LocalSection64 {
        sectname,
        addr,
        size,
        reserved1,
        reserved2,
    })
}

// ELF ingestion (Linux)

fn ingest_elf(
    elf: &goblin::elf::Elf<'_>,
    file_bytes: &[u8],
    slide: usize,
    api: &ApiClasses,
    by_addr: &mut BTreeMap<usize, SymbolEntry>,
    by_name: &mut HashMap<String, usize>,
    chain: &mut HashMap<usize, usize>,
) -> Result<(), BuildError> {
    // Defined function symbols: ST_TYPE == STT_FUNC, sym.st_value != 0,
    // sym.st_shndx != SHN_UNDEF. Iterate .symtab if present; fall back
    // to .dynsym (always present in shared libs).
    let collect_defined = |symtab: &goblin::elf::Symtab<'_>,
                           strtab: &goblin::strtab::Strtab<'_>|
     -> Vec<(String, usize, usize)> {
        let mut out: Vec<(String, usize, usize)> = Vec::new();
        for sym in symtab.iter() {
            let st_type = sym.st_type();
            if st_type != goblin::elf::sym::STT_FUNC && st_type != goblin::elf::sym::STT_OBJECT {
                continue;
            }
            if sym.st_value == 0 {
                continue;
            }
            if sym.st_shndx == goblin::elf::section_header::SHN_UNDEF as usize {
                continue;
            }
            let name = match strtab.get_at(sym.st_name) {
                Some(s) => s,
                None => continue,
            };
            if name.is_empty() {
                continue;
            }
            out.push((
                name.to_string(),
                sym.st_value as usize,
                sym.st_size as usize,
            ));
        }
        out
    };

    let mut defined = collect_defined(&elf.syms, &elf.strtab);
    if defined.is_empty() {
        defined = collect_defined(&elf.dynsyms, &elf.dynstrtab);
    }

    // Sort by address. Compute sizes either from sym.st_size (when
    // present) or from next - this.
    defined.sort_by_key(|(_, addr, _)| *addr);
    let mut prev_idx: Option<usize> = None;
    for i in 0..defined.len() {
        let (name, addr, size_hint) = &defined[i];
        let live_addr = addr + slide;
        let size = if *size_hint > 0 {
            *size_hint
        } else if i + 1 < defined.len() {
            defined[i + 1].1.saturating_sub(*addr)
        } else {
            // Last symbol — no upper bound. Use a small conservative
            // window so we don't read past the section end. Section
            // boundary computation would be cleaner; defer to M8.9.
            512
        };
        if size == 0 {
            continue;
        }
        let bytes: Option<&'static [u8]> = unsafe {
            if live_addr != 0 && size > 0 {
                Some(core::slice::from_raw_parts(live_addr as *const u8, size))
            } else {
                None
            }
        };
        let classification = classify_for_name(name, api);
        by_addr.entry(live_addr).or_insert(SymbolEntry {
            canonical_name: name.clone(),
            canonical_addr: live_addr,
            synthetic_addr: live_addr, // assigned in pass 2
            size,
            bytes,
            kind: SymKind::Function,
            classification,
        });
        by_name.entry(name.clone()).or_insert(live_addr);
        prev_idx = Some(i);
    }
    let _ = prev_idx;
    let _ = file_bytes;
    // ELF `.plt` / `.got.plt` stub chaining is not yet implemented.
    let _ = chain;

    Ok(())
}

// Name normalization and classification

/// Ranks a symbol name by public visibility so C-ABI names (`_Az*`/`Az*`) beat Rust-mangled aliases
/// at the same address.
fn public_name_score(name: &str) -> u32 {
    let stripped = name.trim_start_matches('_');
    if stripped.starts_with("Az") {
        return 100;
    }
    // Other public C names — anything not starting with the
    // double-underscore mangling prefixes.
    if !name.starts_with("__") && !name.starts_with("_Z") && !name.starts_with("_R") {
        return 80;
    }
    0
}

fn strip_leading_underscore(name: &str) -> String {
    // Strip one leading `_` to match `dladdr` on macOS while preserving the second `_` on
    // Rust-mangled names (`__ZN...`, `__rust_alloc`).
    name.strip_prefix('_').unwrap_or(name).to_string()
}

/// Classifies a canonical symbol name (`api.json` for `Az*`, runtime/libc bridge heuristics,
/// or crate-level recursion rules).
fn classify_for_name(name: &str, api: &ApiClasses) -> FnClass {
    // 1) Runtime allocator and helper-IR bridge symbols (strip leading `_` to match macOS/Linux/v0 forms).
    let stripped = name.trim_start_matches('_');
    // MSVC Win-x64 stack probe (`__chkstk` / `_alloca_probe`): callers pass frame size in `RAX`
    // and execute `sub rsp, rax` immediately after, so helper IR must leave `RAX` unchanged
    // instead of returning 0. Note `_alloca_probe` arrives here as `alloca_probe`.
    if stripped == "chkstk" || stripped.starts_with("alloca_probe") {
        return FnClass::ChkStk;
    }
    // Match `rust_alloc_zeroed` and `rust_realloc` before `rust_alloc` to avoid prefix collisions.
    for variant in ["rust_realloc", "rdl_realloc", "rg_realloc"] {
        if stripped == variant || stripped.ends_with(variant) {
            return FnClass::BumpRealloc;
        }
    }
    for variant in ["rust_dealloc", "rdl_dealloc", "rg_dealloc"] {
        if stripped == variant || stripped.ends_with(variant) {
            return FnClass::BumpDealloc;
        }
    }
    for variant in ["rust_alloc_zeroed", "rdl_alloc_zeroed", "rg_alloc_zeroed"] {
        if stripped == variant || stripped.ends_with(variant) {
            return FnClass::BumpAlloc;
        }
    }
    for variant in ["rust_alloc", "rdl_alloc", "rg_alloc"] {
        if stripped == variant || stripped.ends_with(variant) {
            return FnClass::BumpAlloc;
        }
    }
    // Route LTO-inlined OS heap allocator shims (`sys::alloc::*`, `process_heap*`) to bump
    // helpers (free -> realloc -> win-heap -> alloc).
    {
        let is_platform_alloc_mod =
            stripped.contains("sys::alloc::") || stripped.contains("sys..alloc..");
        if is_platform_alloc_mod || stripped.contains("process_heap") {
            if stripped.contains("free") || stripped.contains("dealloc") {
                return FnClass::BumpDealloc;
            }
            if stripped.contains("realloc") {
                return FnClass::BumpRealloc;
            }
            if stripped.contains("process_heap_alloc") {
                // HeapAlloc(heap, flags, dwBytes): size is arg 3.
                return FnClass::BumpAllocWinHeap;
            }
            if stripped.contains("alloc") {
                return FnClass::BumpAlloc;
            }
        }
    }
    // Out-of-image libc `memcpy`/`memmove` (`_chk`, `_platform_*`): emit `@llvm.memmove` helper IR.
    {
        let core = stripped.strip_prefix("platform_").unwrap_or(stripped);
        if core.starts_with("memcpy") || core.starts_with("memmove") {
            return FnClass::LibcMemcpy;
        }
        // libc `memset`: emit `@llvm.memset` so hashbrown initializes empty control bytes to 0xFF.
        if core.starts_with("memset") {
            return FnClass::LibcMemset;
        }
        // libc `snprintf`/`vsnprintf`: emit minimal `"%d"` formatter helper IR.
        if core.starts_with("snprintf") || core.starts_with("vsnprintf") {
            return FnClass::LibcSnprintf;
        }
        // Windows UCRT `__stdio_common_vsprintf` backend for inline `snprintf`.
        if core.starts_with("stdio_common_vsprintf") {
            return FnClass::LibcSnprintf;
        }
    }
    // `std::env::var_os` zeroes the sret `Option<OsString>` (`None`); `hashmap_random_keys`
    // returns a fixed non-zero SipHash seed so lifted HashMaps probe consistently.
    if stripped.contains("env::var_os") || stripped.contains("env..var_os") {
        return FnClass::EnvVarOs;
    }
    // Note: MSVC `__chkstk` / `_alloca_probe` is matched earlier at the top of this function.
    if stripped.contains("hashmap_random_keys") {
        return FnClass::HashmapRandomKeys;
    }
    // Cut `azul_layout::solver3::display_list` painters to `Leaf` (web emits DOM patches rather
    // than display lists, gated by `LayoutCache::display_list_options.skip`). Keep the module-path
    // prefix check and exclude `alloc`/`core`/`std` generics that only reference display-list types.
    {
        let is_std_generic =
            name.starts_with("alloc::") || name.starts_with("core::") || name.starts_with("std::");
        if name.contains("display_list::") && !is_std_generic {
            return FnClass::Leaf;
        }
    }
    // Stub profiling `probe` spans to `Leaf` (`Span::drop` touches TLS unavailable in wasm).
    if (name.contains("azul_layout") || name.contains("azul_core")) && name.contains("probe") {
        return FnClass::Leaf;
    }
    // Match `az_call_indirect_layout4` before `az_call_indirect` since it is a superstring.
    if stripped == "az_call_indirect_layout4" || stripped.ends_with("az_call_indirect_layout4") {
        return FnClass::CallIndirectLayout4;
    }
    if stripped == "az_call_indirect" || stripped.ends_with("az_call_indirect") {
        return FnClass::CallIndirect;
    }
    if stripped == "az_resolve_callback" || stripped.ends_with("az_resolve_callback") {
        return FnClass::ResolveCallback;
    }
    if stripped == "az_host_post" || stripped.ends_with("az_host_post") {
        return FnClass::HostRequest;
    }

    // 2) `api.json` overrides for `Az*` names (`Framework` uses `BoundaryImport` when `shards` is
    //    enabled via `AZ_ENABLE_SHARDS=1` without `AZ_BUNDLED_LEGACY=1`; `ServerEntryPoint` -> `NeverLift`;
    //    `ReplaceWithDomPatcher` -> `Leaf`).
    if let Some(api_class) = api.by_name.get(name) {
        return match api_class {
            ApiFnClass::Framework => {
                if api.shards {
                    FnClass::BoundaryImport
                } else {
                    FnClass::Recursable
                }
            }
            ApiFnClass::ServerEntryPoint => FnClass::NeverLift,
            ApiFnClass::ReplaceWithDomPatcher => FnClass::Leaf,
        };
    }

    // 3) System/runtime prefixes -> `Leaf` (typed extern, never lift).
    let system_prefixes = ["_dyld", "_dispatch", "_pthread", "_objc_"];
    for prefix in &system_prefixes {
        if name.starts_with(prefix) {
            return FnClass::Leaf;
        }
    }
    if name.contains("___rustc") || name.contains("__rust_") {
        return FnClass::Leaf;
    }
    // `resolve_intrinsic_track_sizes` (~67 KB CSS grid track-sizing function) stalls `remill-lift`;
    // mark `NeverLift` unless CSS grid layout support is added.
    if name.contains("resolve_intrinsic_track_sizes") {
        return FnClass::NeverLift;
    }
    // Display-style paths from Windows PDB module procs (LTO-internalized locals without public symbols):
    // panic paths -> `NeverLift`, `alloc`/`core` -> `Recursable`, noisy runtime crates -> `Leaf`.
    if !name.starts_with("_ZN") && !name.starts_with("_R") && name.contains("::") {
        let lead = name.trim_start_matches('_');
        let crate_name: String = lead
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let is_panic_path = name.contains("panicking::")
            || name.contains("handle_alloc_error")
            || name.contains("capacity_overflow")
            || name.contains("begin_panic")
            || name.contains("rust_begin_unwind")
            || name.contains("panic_access_error")
            || name.contains("already_borrowed")
            || name.contains("unwrap_failed")
            || name.contains("expect_failed")
            || name.contains("slice_start_index_len_fail")
            || name.contains("slice_end_index_len_fail")
            || name.contains("slice_index_order_fail")
            || name.contains("panic_nounwind")
            || name.contains("panic_bounds_check")
            || name.contains("panic_fmt");
        if is_panic_path {
            return FnClass::NeverLift;
        }
        match crate_name.as_str() {
            "alloc" | "core" => {
                // Known-trap carve-out kept from the mangled branch:
                // core::ops::function::impls (FnOnce shims).
                if name.contains("ops::function::impls") {
                    return FnClass::Leaf;
                }
                return FnClass::Recursable;
            }
            "std" | "compiler_builtins" | "panic_abort" | "panic_unwind" | "rustc_demangle"
            | "backtrace" | "addr2line" | "gimli" | "object" | "miniz_oxide" => {
                if name.contains("hashmap_random_keys") {
                    return FnClass::HashmapRandomKeys;
                }
                return FnClass::Leaf;
            }
            _ => return FnClass::Recursable,
        }
    }
    // Itanium-mangled Rust internals: `_ZN<len><crate>...`.
    if let Some(rest) = name.strip_prefix("_ZN") {
        let mut digits = 0usize;
        for c in rest.chars() {
            if c.is_ascii_digit() {
                digits += 1;
            } else {
                break;
            }
        }
        if digits > 0 {
            if let Ok(len) = rest[..digits].parse::<usize>() {
                let name_start = digits;
                let name_end = name_start + len;
                if name_end <= rest.len() {
                    let crate_name = &rest[name_start..name_end];
                    let runtime_crates = [
                        "core",
                        "std",
                        "alloc",
                        "compiler_builtins",
                        "panic_abort",
                        "panic_unwind",
                        "rustc_demangle",
                        "backtrace",
                        "addr2line",
                        "gimli",
                        "object",
                        "miniz_oxide",
                    ];
                    if runtime_crates.iter().any(|c| *c == crate_name) {
                        // Diverging (`-> !`) panic and error helpers never restore SP, so trap via
                        // `NeverLift` instead of returning a corrupt frame from a `Leaf` stub.
                        if name.contains("9panicking")
                            || name.contains("handle_alloc_error")
                            || name.contains("capacity_overflow")
                            || name.contains("begin_panic")
                            || name.contains("rust_begin_unwind")
                            // Additional `-> !` helpers that would otherwise fall through into
                            // post-`bl` padding (`__remill_missing_block`).
                            || name.contains("panic_access_error")     // std::thread::local
                            || name.contains("already_borrowed")       // core::cell RefCell
                            || name.contains("unwrap_failed")          // Option/Result
                            || name.contains("expect_failed")
                            || name.contains("slice_index_fail")
                            || name.contains("slice_error_fail")
                            || name.contains("slice_start_index_len_fail")
                            || name.contains("slice_end_index_len_fail")
                            || name.contains("slice_index_order_fail")
                            || name.contains("slice_index_overflow_fail")
                            || name.contains("str_index_overflow_fail")
                            || name.contains("panic_cannot_unwind")
                            || name.contains("panic_nounwind")
                        {
                            return FnClass::NeverLift;
                        }
                        // `core` and `alloc` are `no_std` pure-compute crates (their syscall,
                        // allocator, and panic edges are already handled above), so
                        // out-of-line monomorphizations must run rather than stub to Leaf.
                        // Specific arms below are kept only where still relevant or shadowed.
                        if crate_name == "core" && name.contains("8function5impls") {
                            // Blanket fn-ptr impls (`impl Fn for &F`, etc.) lift to an
                            // `unreachable` trap that poisons the cascade; keep Leaf until fixed.
                            return FnClass::Leaf;
                        }
                        if crate_name == "alloc" || crate_name == "core" {
                            return FnClass::Recursable;
                        }
                        // Shadowed by the alloc/core return above: `Vec::from_iter`/collect,
                        // `raw_vec`, and `BTreeMap` drop/advance helpers mutate through sret or
                        // `&mut self` and cannot be Leaf no-ops.
                        if crate_name == "alloc"
                            && (name.contains("raw_vec")
                                || name.contains("btree")
                                || name.contains("from_iter")
                                || name.contains("in_place_collect")
                                || name.contains("spec_from_iter")
                                || name.contains("spec_extend")
                                || name.contains("extend_trusted")
                                || name.contains("extend_desugared"))
                        {
                            return FnClass::Recursable;
                        }
                        // Shadowed by the alloc/core return above: `Vec::resize`, `slice::sort`,
                        // and `slice::binary_search` must execute for CSS cascade/layout (and
                        // `binary_search` keeps font-size lookups off `get_property_slow`).
                        if (crate_name == "alloc"
                            && name.contains("3vec")
                            && name.contains("6resize"))
                            || (crate_name == "core"
                                && name.contains("5slice")
                                && name.contains("4sort"))
                            || (crate_name == "core"
                                && name.contains("5slice")
                                && name.contains("binary_search"))
                        {
                            return FnClass::Recursable;
                        }
                        // Shadowed by the alloc/core return above: UTF-8 validation/conversion
                        // must execute (the required NEON cmhi/CMHS ops are supported).
                        if (crate_name == "alloc" || crate_name == "core") && name.contains("utf8")
                        {
                            return FnClass::Recursable;
                        }
                        // Shadowed by the alloc/core return above: closure-dispatch trampolines
                        // must lift so the recursive walk discovers the underlying closure body.
                        if crate_name == "core"
                            && (name.contains("6FnOnce9call_once")
                                || name.contains("5FnMut8call_mut")
                                || name.contains("8function2Fn4call"))
                        {
                            return FnClass::Recursable;
                        }
                        // Lazy-init primitives call their initializer closure and store the result
                        // through `&self`, so they must lift rather than stub to Leaf.
                        if name.contains("OnceLock")
                            || name.contains("OnceCell")
                            || name.contains("once_lock")
                            || name.contains("once_cell")
                            || name.contains("OnceBox")     // OnceLock storage: initialize() stores the value
                            || name.contains("once_box")
                            || name.contains("get_or_init")
                        {
                            return FnClass::Recursable;
                        }
                        // Leave remaining unexamined runtime items as Leaf (`core::ops::function::impls`
                        // stays Leaf above due to its `unreachable` trap).
                        return FnClass::Leaf;
                    }
                    // `allsorts_azul` (font shaping/tables) lifts as Recursable now that
                    // exact jump-table devirtualization resolves its parsers (~600 extra deps).
                    // Workspace and lifted third-party crates (`azul_*`, `webrender_*`, `serde_*`)
                    // default to Recursable.
                    return FnClass::Recursable;
                }
            }
        }
        return FnClass::Leaf;
    }
    if name.starts_with("_R") {
        // v0 mangling — conservatively Leaf (rare in our lift path
        // and the recursive walk into them tends to be runtime).
        return FnClass::Leaf;
    }
    // C-internal libSystem entry points (`_main`, `_malloc`, `_memcpy`).
    if let Some(rest) = name.strip_prefix('_') {
        if !rest.starts_with("Az") {
            return FnClass::Leaf;
        }
    }
    // Az-prefixed but not in api.json — bare extern. Treat as
    // Recursable so the transitive walker can pick up cb-on-cb chains.
    FnClass::Recursable
}

/// Derives a Mach-O image's `(native_min, native_max)` file-vmaddr span across segments
/// (excluding `__PAGEZERO`) for synthetic address rebasing.
fn macho_image_text_data_range(
    macho: &goblin::mach::MachO<'_>,
    _file_bytes: &[u8],
) -> (usize, usize) {
    use goblin::mach::load_command::CommandVariant;
    let mut min: u64 = u64::MAX;
    let mut max: u64 = 0;
    for lc in &macho.load_commands {
        if let CommandVariant::Segment64(seg64) = &lc.command {
            let segname = trim_macho_name(&seg64.segname);
            if segname == "__PAGEZERO" {
                continue;
            }
            let start = seg64.vmaddr;
            let end = start.saturating_add(seg64.vmsize);
            if end > start {
                if start < min {
                    min = start;
                }
                if end > max {
                    max = end;
                }
            }
        }
    }
    if min == u64::MAX {
        (0, 0)
    } else {
        (min as usize, max as usize)
    }
}

/// ELF sibling of [`macho_image_text_data_range`] taking the union of `PT_LOAD` virtual address ranges.
fn elf_image_text_data_range(elf: &goblin::elf::Elf<'_>, _file_bytes: &[u8]) -> (usize, usize) {
    let mut min: u64 = u64::MAX;
    let mut max: u64 = 0;
    for ph in &elf.program_headers {
        if ph.p_type != goblin::elf::program_header::PT_LOAD || ph.p_memsz == 0 {
            continue;
        }
        let start = ph.p_vaddr;
        let end = start.saturating_add(ph.p_memsz);
        if start < min {
            min = start;
        }
        if end > max {
            max = end;
        }
    }
    if min == u64::MAX {
        (0, 0)
    } else {
        (min as usize, max as usize)
    }
}

/// Enumerates Mach-O `__TEXT.__cstring`, `__TEXT.__const`, `__DATA.__data`, and `__DATA.__const`
/// sections whose 32-bit truncated runtime address fits within `wasm_offset_limit`, returning
/// `(file_vmaddr, size)` pairs for low-32 data mirroring.
pub(crate) fn collect_macho_low32_sections(
    macho: &goblin::mach::MachO<'_>,
    file_bytes: &[u8],
    slide: usize,
    wasm_offset_limit: u32,
) -> Vec<(u64, u64)> {
    use goblin::mach::load_command::{
        CommandVariant, SIZEOF_SECTION_64, SIZEOF_SEGMENT_COMMAND_64,
    };
    let mut out = Vec::new();
    let want = |segname: &str, sectname: &str| -> bool {
        matches!(
            (segname, sectname),
            ("__TEXT", "__cstring")
                | ("__TEXT", "__const")
                | ("__DATA", "__data")
                | ("__DATA", "__const")
                | ("__DATA_CONST", "__const")
        )
    };
    for lc in &macho.load_commands {
        let CommandVariant::Segment64(seg64) = &lc.command else {
            continue;
        };
        let segname = trim_macho_name(&seg64.segname);
        let sections_off = lc.offset + SIZEOF_SEGMENT_COMMAND_64;
        for i in 0..seg64.nsects as usize {
            let off = sections_off + i * SIZEOF_SECTION_64;
            if off + SIZEOF_SECTION_64 > file_bytes.len() {
                break;
            }
            let Some(s) = parse_section64(&file_bytes[off..off + SIZEOF_SECTION_64]) else {
                continue;
            };
            let sectname = trim_macho_name(&s.sectname);
            if !want(segname, sectname) {
                continue;
            }
            let live = (s.addr as usize).wrapping_add(slide);
            let truncated = (live as u64) & 0xFFFF_FFFF;
            if truncated == 0 || truncated.saturating_add(s.size) > wasm_offset_limit as u64 {
                continue;
            }
            out.push((s.addr, s.size));
        }
    }
    out
}

/// Collects macOS `__DATA.__thread_vars` (24-byte `{thunk, key, offset}` descriptors) and
/// `__DATA.__thread_data` (`__thread_bss` follows contiguously and uses wasm zero-init).
/// `transpiler_remill.rs` rewrites mirrored thunks to `AZ_TLV_MAGIC_PC` and resolves them to
/// `tls_base + descriptor.offset` in single-threaded wasm.
fn collect_macho_tlv_regions(
    macho: &goblin::mach::MachO<'_>,
    file_bytes: &[u8],
    slide: usize,
    path: &std::path::Path,
) -> Vec<TlvRegion> {
    use goblin::mach::load_command::{
        CommandVariant, SIZEOF_SECTION_64, SIZEOF_SEGMENT_COMMAND_64,
    };
    // Restrict to `libazul` (the only lifted image) so `tlv_regions.first()` is unambiguous.
    if !path
        .file_name()
        .and_then(|f| f.to_str())
        .map(|f| f.contains("libazul"))
        .unwrap_or(false)
    {
        return Vec::new();
    }
    let mut vars: Option<(usize, usize)> = None;
    let mut data: Option<(usize, usize)> = None;
    for lc in &macho.load_commands {
        let CommandVariant::Segment64(seg64) = &lc.command else {
            continue;
        };
        if trim_macho_name(&seg64.segname) != "__DATA" {
            continue;
        }
        let sections_off = lc.offset + SIZEOF_SEGMENT_COMMAND_64;
        for i in 0..seg64.nsects as usize {
            let off = sections_off + i * SIZEOF_SECTION_64;
            if off + SIZEOF_SECTION_64 > file_bytes.len() {
                break;
            }
            let Some(s) = parse_section64(&file_bytes[off..off + SIZEOF_SECTION_64]) else {
                continue;
            };
            let live = (s.addr as usize).wrapping_add(slide);
            match trim_macho_name(&s.sectname) {
                "__thread_vars" => vars = Some((live, s.size as usize)),
                "__thread_data" => data = Some((live, s.size as usize)),
                _ => {}
            }
        }
    }
    match (vars, data) {
        (Some((vs, vsz)), Some((ds, dsz))) if vsz > 0 => {
            eprintln!(
                "[azul-web] TLV: {} __thread_vars live=0x{:x}+0x{:x} __thread_data \
                 live=0x{:x}+0x{:x}",
                path.file_name().and_then(|f| f.to_str()).unwrap_or("?"),
                vs,
                vsz,
                ds,
                dsz,
            );
            vec![TlvRegion {
                vars_start: vs,
                vars_size: vsz,
                tls_base: ds,
                tls_data_size: dsz,
            }]
        }
        // Skip all-bss TLS blocks without `__thread_data` since offsets have no data anchor.
        _ => Vec::new(),
    }
}

/// Finds hashbrown `EMPTY_GROUP` (`0xFF` * `Group::WIDTH`) runs in `libazul` as native
/// `(addr, len)` ranges to mirror precisely (avoiding whole-page mirroring that could
/// re-translate pointer-shaped const data), preventing empty maps from reading `0x00`
/// control bytes (all-full) and looping forever.
pub(crate) fn find_hashbrown_empty_group_ranges() -> &'static [(usize, usize)] {
    static RANGES: std::sync::OnceLock<Vec<(usize, usize)>> = std::sync::OnceLock::new();
    RANGES
        .get_or_init(compute_hashbrown_empty_group_ranges)
        .as_slice()
}

fn compute_hashbrown_empty_group_ranges() -> Vec<(usize, usize)> {
    use goblin::mach::load_command::{
        CommandVariant, SIZEOF_SECTION_64, SIZEOF_SEGMENT_COMMAND_64,
    };
    let images = match enumerate_loaded_images() {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let mut out: Vec<(usize, usize)> = Vec::new();
    for img in &images {
        if img.bytes.is_empty() || !img.path.to_string_lossy().contains("libazul") {
            continue;
        }
        let macho = match goblin::Object::parse(&img.bytes) {
            Ok(goblin::Object::Mach(goblin::mach::Mach::Binary(m))) => m,
            Ok(goblin::Object::Mach(goblin::mach::Mach::Fat(f))) => {
                match pick_fat_slice(&f, &img.bytes) {
                    Ok(Some(m)) => m,
                    _ => continue,
                }
            }
            _ => continue,
        };
        let slide = img.slide;
        let (minv, maxv) = macho_image_text_data_range(&macho, &img.bytes);
        if minv == 0 && maxv == 0 {
            continue;
        }
        let img_lo = minv.wrapping_add(slide);
        let img_hi = maxv.wrapping_add(slide);
        // Locate `__TEXT.__text` (readable) and `__const` sections to scan for `EMPTY_GROUP`.
        let mut text: Option<(usize, usize)> = None; // (native_lo, size)
        let mut const_secs: Vec<(usize, usize)> = Vec::new(); // (native_lo, size)
        for lc in &macho.load_commands {
            let CommandVariant::Segment64(seg64) = &lc.command else {
                continue;
            };
            let sections_off = lc.offset + SIZEOF_SEGMENT_COMMAND_64;
            for i in 0..seg64.nsects as usize {
                let so = sections_off + i * SIZEOF_SECTION_64;
                if so + SIZEOF_SECTION_64 > img.bytes.len() {
                    break;
                }
                let Some(s) = parse_section64(&img.bytes[so..so + SIZEOF_SECTION_64]) else {
                    continue;
                };
                let nm = trim_macho_name(&s.sectname);
                if nm == "__text" {
                    text = Some(((s.addr as usize).wrapping_add(slide), s.size as usize));
                } else if nm == "__const" && s.size > 0 {
                    const_secs.push(((s.addr as usize).wrapping_add(slide), s.size as usize));
                }
            }
        }
        let Some((text_lo, tsize)) = text else {
            continue;
        };
        if tsize < 8 || text_lo < img_lo || text_lo + tsize > img_hi {
            continue;
        }
        // PIC `adrp`/`add` immediates are not rebased, so the mapped bytes match
        // the file; reading the contiguous, mapped __text section is safe.
        let code = unsafe { core::slice::from_raw_parts(text_lo as *const u8, tsize) };
        let rd32 = |i: usize| -> u32 {
            u32::from_le_bytes([code[i], code[i + 1], code[i + 2], code[i + 3]])
        };
        let mut seen: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut o = 0usize;
        while o + 4 <= tsize {
            let instr = rd32(o);
            // Match ADRP instruction (bit31 == 1, bits 28..24 == 0b10000).
            if (instr >> 31) == 1 && ((instr >> 24) & 0x1F) == 0x10 {
                let rd = instr & 0x1F;
                let immlo = (instr >> 29) & 0x3;
                let immhi = (instr >> 5) & 0x7FFFF;
                let imm21 = ((immhi << 2) | immlo) as i64;
                let signed = if imm21 & (1 << 20) != 0 {
                    imm21 | !0x1F_FFFF
                } else {
                    imm21
                };
                let pc = text_lo + o;
                let pg = (((pc & !0xFFF) as i64).wrapping_add(signed << 12)) as usize;
                // Look ahead a few instructions for `add Xd, Xd, #imm12` (sh=0).
                let mut k = 1usize;
                while k <= 5 {
                    let o2 = o + k * 4;
                    if o2 + 4 > tsize {
                        break;
                    }
                    let i2 = rd32(o2);
                    // ADD (immediate) 64-bit, S=0, op=0: (i2 & 0xFF80_0000) == 0x9100_0000.
                    if (i2 & 0xFF80_0000) == 0x9100_0000
                        && ((i2 >> 5) & 0x1F) == rd
                        && (i2 & 0x1F) == rd
                        && ((i2 >> 22) & 1) == 0
                    {
                        let imm12 = ((i2 >> 10) & 0xFFF) as usize;
                        let target = pg.wrapping_add(imm12);
                        if (target & 0x7) == 0 && target >= img_lo && target + 8 <= img_hi {
                            let max_rl = core::cmp::min(64, img_hi - target);
                            let tb =
                                unsafe { core::slice::from_raw_parts(target as *const u8, max_rl) };
                            let mut rl = 0usize;
                            while rl < max_rl && tb[rl] == 0xFF {
                                rl += 1;
                            }
                            if rl >= 8 && seen.insert(target) {
                                out.push((target, rl));
                            }
                        }
                        break;
                    }
                    k += 1;
                }
            }
            o += 4;
        }
        // Scan `__const` sections for `EMPTY_GROUP` reached via rebased empty-table `ctrl` pointers
        // (missed by direct `adrp`+`add` code scans), capping mirrored runs at 256 B and deduping.
        for &(sec_lo, sec_size) in &const_secs {
            if sec_lo < img_lo || sec_lo.wrapping_add(sec_size) > img_hi {
                continue;
            }
            // SAFETY: __const lives in a mapped, read-only image segment for the process
            // lifetime; reading `sec_size` contiguous bytes is sound.
            let blob = unsafe { core::slice::from_raw_parts(sec_lo as *const u8, sec_size) };
            let mut i = 0usize;
            while i < sec_size {
                if blob[i] != 0xFF {
                    i += 1;
                    continue;
                }
                let start = i;
                while i < sec_size && blob[i] == 0xFF {
                    i += 1;
                }
                let run_len = i - start;
                let target = sec_lo + start;
                // Require >= 8 contiguous 0xFF bytes at 8-byte alignment: portable hashbrown
                // `Group` uses `WIDTH = size_of::<usize>() = 8` (`[0xFF; 8]`), not 16-byte NEON.
                // Extra 8-byte `0xFF` matches (e.g., `-1` i64) stay unchanged from the native image.
                if run_len >= 8 && (target & 0x7) == 0 && seen.insert(target) {
                    out.push((target, core::cmp::min(run_len, 256)));
                }
            }
        }
    }
    out
}

/// ELF sibling of [`collect_macho_low32_sections`] targeting `.rodata`, `.data`, and
/// `.data.rel.ro` within `wasm_offset_limit` after 32-bit truncation.
pub(crate) fn collect_elf_low32_sections(
    elf: &goblin::elf::Elf<'_>,
    file_bytes: &[u8],
    slide: usize,
    wasm_offset_limit: u32,
) -> Vec<(u64, u64)> {
    let _ = file_bytes;
    let mut out = Vec::new();
    for sh in &elf.section_headers {
        let Some(name) = elf.shdr_strtab.get_at(sh.sh_name) else {
            continue;
        };
        if !matches!(name, ".rodata" | ".data" | ".data.rel.ro") {
            continue;
        }
        let live = (sh.sh_addr as usize).wrapping_add(slide);
        let truncated = (live as u64) & 0xFFFF_FFFF;
        if truncated == 0 || truncated.saturating_add(sh.sh_size) > wasm_offset_limit as u64 {
            continue;
        }
        out.push((sh.sh_addr, sh.sh_size));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_underscore_handles_mangled_names() {
        assert_eq!(strip_leading_underscore("_AzApp_create"), "AzApp_create");
        assert_eq!(strip_leading_underscore("__rust_alloc"), "_rust_alloc");
        assert_eq!(strip_leading_underscore("foo"), "foo");
    }

    #[test]
    fn classify_bump_alloc_variants() {
        let api = ApiClasses::default();
        for n in &["__rust_alloc", "___rust_alloc", "_rust_alloc", "rust_alloc"] {
            assert_eq!(
                classify_for_name(n, &api),
                FnClass::BumpAlloc,
                "expected BumpAlloc for {}",
                n
            );
        }
        for n in &["__rust_alloc_zeroed", "___rust_alloc_zeroed"] {
            assert_eq!(
                classify_for_name(n, &api),
                FnClass::BumpAlloc,
                "expected BumpAlloc for {}",
                n
            );
        }
    }

    #[test]
    fn classify_az_via_api() {
        let mut api = ApiClasses::default();
        api.by_name
            .insert("AzApp_create".to_string(), ApiFnClass::Framework);
        api.by_name
            .insert("AzApp_run".to_string(), ApiFnClass::ServerEntryPoint);
        assert_eq!(classify_for_name("AzApp_create", &api), FnClass::Recursable);
        assert_eq!(classify_for_name("AzApp_run", &api), FnClass::NeverLift);
        // Bare Az* not in api.json → Recursable (transitively reachable
        // user-bound cb names land here).
        assert_eq!(classify_for_name("AzMyHelper", &api), FnClass::Recursable);
    }

    #[test]
    fn classify_runtime_crates() {
        let api = ApiClasses::default();
        // Diverging panic helpers must trap (`NeverLift`), not return.
        assert_eq!(
            classify_for_name("_ZN4core9panicking5panicE", &api),
            FnClass::NeverLift
        );
        // Out-of-line alloc/core monomorphizations must be lifted (`Recursable`), not no-op stubbed.
        assert_eq!(
            classify_for_name("_ZN5alloc3str17join_generic_copy17h9c9d2f7abfe94f50E", &api),
            FnClass::Recursable
        );
        // std stays Leaf-by-default (syscall surface).
        assert_eq!(
            classify_for_name("_ZN3std2io5stdio6_printE", &api),
            FnClass::Leaf
        );
        // Known landmine stays stubbed: core fn-ptr blanket impls.
        assert_eq!(
            classify_for_name("_ZN4core3ops8function5impls5whatever17h00E", &api),
            FnClass::Leaf
        );
    }

    #[test]
    fn classify_own_crate_as_recursable() {
        let api = ApiClasses::default();
        // _ZN9azul_core3dom3DomE
        assert_eq!(
            classify_for_name("_ZN9azul_core3dom3DomE", &api),
            FnClass::Recursable
        );
    }
}

#[cfg(test)]
#[path = "symbol_table_test.rs"]
mod shard_tests;
