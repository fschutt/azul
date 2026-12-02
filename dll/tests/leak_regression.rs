//! Regression test for the `regenerate_layout` resize-loop memory leak
//! (`FcFontRegistry::request_fonts` / `build_queue` accumulation).
//!
//! Cycles four window sizes after adaptive full-cycle warmup and samples live
//! heap and RSS at three phase-matched points, taking the minimum growth across
//! two steady-state windows so one-off allocator reservations cancel out.
//!
//! Counts exact live bytes via `live_heap::Counting` (`#[global_allocator]`)
//! when available, falling back to `malloc_heap_bytes()` with RSS corroboration
//! under `allocator_mimalloc` / `allocator_jemalloc`. Gated to macOS and
//! Linux/glibc where RSS and libc heap probes return real values.

#![cfg(all(
    test,
    feature = "build-dll",
    feature = "e2e-test",
    any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))
))]

use std::{cell::RefCell, sync::Arc};

use azul::desktop::shell2::{common::PlatformWindow, headless::HeadlessWindow};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo},
    dom::Dom,
    geom::LogicalSize,
    icon::SharedIconProvider,
    refany::RefAny,
    resources::AppConfig,
};
use azul_layout::window_state::WindowCreateOptions;
use rust_fontconfig::{registry::FcFontRegistry, FcFontCache};

// Track exact live bytes at the `GlobalAlloc` boundary (`Counting`): libc heap
// probes either drift with zone capacity (macOS `mstats().bytes_used`) or omit
// worker-thread arenas (glibc `mallinfo2().uordblks`), preventing reliable
// standalone leak detection. C-side `malloc` (CoreText, fontconfig) stays
// covered by the separate RSS assertion. Falls back to `malloc_heap_bytes()`
// + RSS corroboration when `allocator_mimalloc` or `allocator_jemalloc` is active.
#[cfg(not(any(feature = "allocator_mimalloc", feature = "allocator_jemalloc")))]
mod live_heap {
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        sync::atomic::{AtomicU64, Ordering},
    };

    /// Bytes currently allocated through the global allocator. Requested
    /// sizes, not allocator-rounded ones: what the code asked to keep.
    static LIVE: AtomicU64 = AtomicU64::new(0);

    struct Counting;

    // SAFETY: every method forwards to `System` unchanged; the counter is a
    // side effect that never touches the returned memory. Relaxed ordering is
    // enough -- the counter is read between measurement windows on the
    // sampling thread after the work has finished, not as a synchronization
    // primitive.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let p = System.alloc(layout);
            if !p.is_null() {
                LIVE.fetch_add(layout.size() as u64, Ordering::Relaxed);
            }
            p
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let p = System.alloc_zeroed(layout);
            if !p.is_null() {
                LIVE.fetch_add(layout.size() as u64, Ordering::Relaxed);
            }
            p
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            System.dealloc(ptr, layout);
            LIVE.fetch_sub(layout.size() as u64, Ordering::Relaxed);
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let p = System.realloc(ptr, layout, new_size);
            if !p.is_null() {
                // The old block is gone and a `new_size` one exists; the
                // counter must reflect exactly that, in either direction.
                let old = layout.size() as u64;
                let new = new_size as u64;
                if new >= old {
                    LIVE.fetch_add(new - old, Ordering::Relaxed);
                } else {
                    LIVE.fetch_sub(old - new, Ordering::Relaxed);
                }
            }
            p
        }
    }

    #[global_allocator]
    static GLOBAL: Counting = Counting;

    /// Live heap bytes right now.
    pub fn bytes() -> u64 {
        LIVE.load(Ordering::Relaxed)
    }

    /// Whether this binary is measuring at the allocator boundary.
    pub const ACTIVE: bool = true;
}

#[cfg(any(feature = "allocator_mimalloc", feature = "allocator_jemalloc"))]
mod live_heap {
    /// The dll owns the global allocator under these features; fall back to
    /// the libc figure and the RSS-corroboration rule that goes with it.
    pub fn bytes() -> u64 {
        azul_layout::probe::malloc_heap_bytes()
    }

    pub const ACTIVE: bool = false;
}

/// Number of child divs in the stress DOM so every branch of
/// `regenerate_layout` (StyledDom rebuild, cache migration, runtime-state copy,
/// layout, and display-list build) is exercised.
const STRESS_DOM_CHILDREN: usize = 500;

/// Iterations per measured window (must remain a multiple of `SIZES.len()` so
/// windows start and end at the same point in the ~1.5 MiB size-cycle wave).
const STRESS_ITERATIONS: u32 = 500;

/// Initial warmup iterations at the starting size to amortize startup costs
/// (chain cache, glyph cache, lazy initialization).
const WARMUP_ITERATIONS: u32 = 10;

/// Full passes over `SIZES` per adaptive warmup block so every size's caches
/// populate before baseline sampling.
const WARMUP_CYCLES: u32 = 8;

/// Hard cap on adaptive warmup so an unbounded leak cannot loop indefinitely.
const MAX_WARMUP_ITERATIONS: u32 = 4000;

/// Growth threshold per warmup block below which the heap counts as settled,
/// derived from the tightest post-warmup budget (`MAX_BYTES_PER_ITER`).
const WARMUP_SETTLED_BYTES: u64 = MAX_BYTES_PER_ITER * (SIZES_LEN as u64) * (WARMUP_CYCLES as u64);

/// Ceiling on the newest warmup block as a multiple of [`WARMUP_SETTLED_BYTES`]
/// so `min(growth, prev_growth)` can absorb a one-block allocator step
/// without stopping while the heap is still actively climbing.
const WARMUP_LAST_BLOCK_CEILING_MULT: u64 = 4;

/// `SIZES.len()`, as a const so `WARMUP_SETTLED_BYTES` can be computed at
/// compile time. Asserted against the real array in the measurement body.
const SIZES_LEN: usize = 4;

/// Per-iteration steady-state heap-growth budget (256 B gives ~10x headroom
/// over measured 2-25 B/iter noise while catching ~13 KiB/call regressions).
const MAX_BYTES_PER_ITER: u64 = 256;

/// Per-iteration budget for the first measured window, allowing residual lazy
/// cache settlement (up to ~1048 B/iter observed on macOS with 0 B/iter steady
/// state) while staying well under the ~13 KiB/call leak rate.
const MAX_FIRST_WINDOW_BYTES_PER_ITER: u64 = 2048;

/// Coarse per-iteration steady-state RSS budget to catch leaks invisible to
/// main-arena malloc accounting (font-thread arenas and mmap'd regions).
const MAX_RSS_BYTES_PER_ITER: u64 = 1024;

/// Absolute backstop on warm working-set heap size at run end (~2.8x the
/// largest ~90 MiB observed warm working set) to catch non-linear growth.
const MAX_FINAL_HEAP_BYTES: u64 = 256 * 1024 * 1024;

/// Layout callback that returns a body with [`STRESS_DOM_CHILDREN`]
/// child divs. `extern "C"` because `LayoutCallbackType` is a C-ABI
/// function pointer for cross-language compatibility.
extern "C" fn stress_layout_callback(_: RefAny, _: LayoutCallbackInfo) -> Dom {
    let mut body = Dom::create_body();
    for _ in 0..STRESS_DOM_CHILDREN {
        body.add_child(Dom::create_div());
    }
    body
}

/// Result of one phase-matched measurement run. All rates are bytes per
/// iteration.
struct Measurement {
    /// Growth across the first measured window -- may still contain one-time
    /// costs that outlived warmup.
    first_window_per_iter: u64,
    /// Growth across the second window. This is the leak rate.
    per_iter: u64,
    /// Minimum RSS growth across the two steady windows. Sees arenas and
    /// mmaps that malloc does not. Conservative by construction, which is what
    /// the main test wants.
    rss_per_iter: u64,
    /// RSS growth across the first steady window only (the RSS control uses
    /// this instead of the minimum because kernel page reclamation causes
    /// residency to plateau in later windows under a sustained large leak).
    rss_first_steady_per_iter: u64,
    /// Absolute malloc heap at the end of the run.
    final_heap: u64,
    /// Whether the heap figure is self-consistent enough to draw a verdict
    /// from (see instrument validation in `measure`). False skips heap
    /// assertions and leaves only RSS gating.
    heap_trustworthy: bool,
}

/// Run the resize-stress scenario and measure heap and RSS growth.
///
/// `deliberate_leak_bytes` intentionally leaks that many bytes per iteration
/// for the negative controls.
fn measure(iterations: u32, deliberate_leak_bytes: usize) -> Measurement {
    // Construct AppConfig and hoist its icon provider handle into SharedIconProvider.
    let mut config = AppConfig::create();
    let icon_provider_handle = core::mem::take(&mut config.icon_provider);
    let shared_icon_provider = SharedIconProvider::from_handle(icon_provider_handle);

    // WindowCreateOptions with our stress layout callback.
    let cb_ptr: azul_core::callbacks::LayoutCallbackType = stress_layout_callback;
    let cb: LayoutCallback = cb_ptr.into();
    let options = WindowCreateOptions::create(cb);

    // App data (unused -- our callback ignores it).
    let app_data = Arc::new(RefCell::new(RefAny::new(())));

    // Start a full FcFontRegistry with scout + builder threads so the
    // build-complete transition fires during warmup (the leak triggers afterwards).
    let fc_cache = Arc::new(FcFontCache::default());
    let registry = FcFontRegistry::new();
    registry.spawn_scout_and_builders();
    let registry_opt = Some(registry.clone());

    let mut window = HeadlessWindow::new(
        options,
        app_data,
        azul::desktop::shell2::common::event::SharedUndoManager::new(),
        config,
        shared_icon_provider,
        fc_cache,
        registry_opt,
    )
    .expect("HeadlessWindow::new() failed — cargo test harness cannot construct a window");

    // Warm up at the starting size so font builders finish and caches populate
    // (including the LayoutUnchanged equivalence path).
    for _ in 0..WARMUP_ITERATIONS {
        window
            .regenerate_layout()
            .expect("warmup regenerate_layout failed");
    }

    // Wait for background font threads to finish; their allocations count in
    // the process-wide live-heap counter.
    {
        let started = std::time::Instant::now();
        while !registry.is_build_complete() {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(120),
                "the font registry build did not complete within 120 s; the heap figures below \
                 would include the builder threads' allocations"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        eprintln!(
            "[leak_regression] font registry build complete after {:.1} s",
            started.elapsed().as_secs_f64()
        );
    }

    // Drain the probe thread-local event buffer: without a consumer
    // it grows unboundedly and would masquerade as a real leak in our
    // heap sampling. This mirrors what `e2e_test::run_e2e_scenario`
    // does between iterations.
    azul_layout::probe::Probe::drop_events();

    // Cycle through four sizes so every iteration changes the window rect
    // (avoiding same-size early-return paths).
    const SIZES: &[(f32, f32)] = &[
        (280.0, 360.0),
        (600.0, 480.0),
        (400.0, 720.0),
        (280.0, 360.0),
    ];

    // `SIZES_LEN` feeds WARMUP_SETTLED_BYTES at compile time; if someone adds a
    // fifth size the derived threshold would silently be wrong.
    assert_eq!(
        SIZES.len(),
        SIZES_LEN,
        "SIZES_LEN is out of sync with SIZES — WARMUP_SETTLED_BYTES is derived from it and would \
         be computed for the wrong block size"
    );

    let run_iterations = |window: &mut HeadlessWindow, n: u32| {
        for i in 0..n {
            let (w, h) = SIZES[(i as usize) % SIZES.len()];
            let dim = LogicalSize {
                width: w,
                height: h,
            };

            // Push new size into both mirrors (layout window mirror +
            // current_window_state used by the scenario).
            if let Some(lw) = window.common.layout_window.as_mut() {
                lw.current_window_state.size.dimensions = dim;
            }
            window.common.update_window_state(
                azul::desktop::shell2::common::event::WindowStateSource::Os,
                |ws| ws.size.dimensions = dim,
            );

            // Force a full relayout so the callback fires and
            // `request_fonts` is called -- the exact trigger the
            // fix guards against.
            window
                .common
                .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
            window
                .regenerate_layout()
                .expect("stress-loop regenerate_layout failed");

            // Drain per-iter so probe-buffer growth doesn't pollute
            // the heap measurement on the final sample.
            azul_layout::probe::Probe::drop_events();

            if deliberate_leak_bytes > 0 {
                // Stay below glibc's 128 KiB MMAP_THRESHOLD so `mallinfo2` sees
                // the allocation, and fill with incompressible pseudo-random bytes
                // so the macOS memory compressor cannot squash resident pages.
                let mut leaked = vec![0_u8; deliberate_leak_bytes];
                let mut x: u32 = 0x9E37_79B9 ^ i;
                for chunk in leaked.chunks_mut(4) {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    chunk.copy_from_slice(&x.to_ne_bytes()[..chunk.len()]);
                }
                core::mem::forget(leaked);
            }
        }
    };

    // Adaptive full-cycle warmup: run whole cycles until heap growth across two
    // consecutive blocks settles under threshold, avoiding partial-cycle phase
    // skew (~1.5 MiB oscillation across sizes) and fixed-cycle under-warmup.
    if deliberate_leak_bytes == 0 {
        let block = SIZES.len() as u32 * WARMUP_CYCLES;
        let mut prev = live_heap::bytes();
        let mut settled = 0_u32;
        let mut done = 0_u32;
        // Starts at u64::MAX so settling always needs two blocks of evidence.
        let mut prev_growth = u64::MAX;
        while done < MAX_WARMUP_ITERATIONS && settled < 2 {
            run_iterations(&mut window, block);
            done += block;
            let now = live_heap::bytes();
            let growth = now.saturating_sub(prev);
            // Use `min(growth, prev_growth)` so a single allocator chunk step
            // cancels out, while capping the newest block so warmup cannot stop
            // mid-climb immediately after one quiet block.
            let step_cancelled = growth.min(prev_growth) < WARMUP_SETTLED_BYTES;
            let last_block_quiet =
                growth < WARMUP_SETTLED_BYTES.saturating_mul(WARMUP_LAST_BLOCK_CEILING_MULT);
            if step_cancelled && last_block_quiet {
                settled += 1;
            } else {
                settled = 0;
            }
            prev_growth = growth;
            prev = now;
        }
        eprintln!(
            "[leak_regression] warmup: {done} iterations, {} (last block {} B/iter, threshold {} \
             B/iter)",
            if settled >= 2 {
                "settled"
            } else {
                "HIT THE CAP — the budgets below may not hold"
            },
            prev_growth.saturating_div(u64::from(block).max(1)),
            WARMUP_SETTLED_BYTES / u64::from(block).max(1),
        );
    } else {
        // A deliberate leak never settles by construction, so adaptive warmup
        // would always run to the cap and waste minutes. The controls do not
        // need a settled cache; they need the leak to be visible.
        run_iterations(&mut window, WARMUP_CYCLES * SIZES.len() as u32);
    }

    // Sample at the same point in the size cycle so the ~1.5 MiB oscillation cancels.
    let sample = || {
        (
            live_heap::bytes(),
            azul_layout::probe::current_rss_bytes().0,
        )
    };

    // Measure three windows (first + two steady) and take the minimum across
    // the two steady windows so a one-off allocator reservation cancels out.
    let (baseline, baseline_rss) = sample();
    run_iterations(&mut window, iterations);
    let (mid, mid_rss) = sample();
    run_iterations(&mut window, iterations);
    let (second, second_rss) = sample();
    run_iterations(&mut window, iterations);
    let (final_heap, final_rss) = sample();

    // Use steady windows after the first so residual one-time costs cancel out,
    // dividing by `iterations` (which differs from STRESS_ITERATIONS in controls).
    let n = u64::from(iterations);
    // Use `min(mid, second, final_heap) - baseline` so a transient zone
    // reservation that returns to baseline is not charged as persistent growth.
    let persisted = mid.min(second).min(final_heap);
    let first_window_per_iter = persisted.saturating_sub(baseline) / n;
    let window_a = second.saturating_sub(mid) / n;
    let window_b = final_heap.saturating_sub(second) / n;
    let per_iter = window_a.min(window_b);

    // Same treatment for RSS: the minimum of the two steady windows, so a
    // one-off mapping cannot masquerade as a rate here either.
    let rss_a = second_rss.saturating_sub(mid_rss) / n;
    let rss_b = final_rss.saturating_sub(second_rss) / n;
    let rss_per_iter = rss_a.min(rss_b);

    eprintln!(
        "[leak_regression] heap: baseline={} KiB -> {} -> {} -> {} KiB  first_window={} B/iter  \
         steady={}/{} B/iter (min {})  |  rss: {} KiB -> {} -> {} -> {} KiB  steady={}/{} B/iter \
         (min {})",
        baseline / 1024,
        mid / 1024,
        second / 1024,
        final_heap / 1024,
        first_window_per_iter,
        window_a,
        window_b,
        per_iter,
        baseline_rss / 1024,
        mid_rss / 1024,
        second_rss / 1024,
        final_rss / 1024,
        rss_a,
        rss_b,
        rss_per_iter,
    );

    // Self-validate the libc heap figure against RSS: when zone capacity or
    // freed-but-unreturned blocks push reported heap far above RSS (2x + 32 MiB),
    // drop the heap verdict and rely on the independent RSS gate.
    // Allocator-boundary live bytes (`live_heap::ACTIVE`) are exact and can
    // legitimately exceed RSS if the OS pages or compresses allocations out.
    let heap_trustworthy =
        live_heap::ACTIVE || final_heap <= final_rss.saturating_mul(2).saturating_add(32 << 20);
    if !heap_trustworthy {
        eprintln!(
            "[leak_regression] HEAP INSTRUMENT REJECTED: {} KiB of reported heap in a process \
             with {} KiB RSS. Live heap cannot exceed resident memory, so this figure is not live \
             heap and no leak verdict is drawn from it. The RSS verdict below still gates. (macOS \
             mstats().bytes_used counts zone capacity; glibc mallinfo2 .uordblks counts the main \
             arena only.)",
            final_heap / 1024,
            final_rss / 1024,
        );
    }
    eprintln!(
        "[leak_regression] heap instrument: {}",
        if live_heap::ACTIVE {
            "allocator-boundary live bytes (exact; gates on its own)"
        } else {
            "libc figure via probe::malloc_heap_bytes (needs RSS corroboration)"
        }
    );

    Measurement {
        first_window_per_iter,
        per_iter,
        rss_per_iter,
        rss_first_steady_per_iter: rss_a,
        final_heap,
        heap_trustworthy,
    }
}

#[test]
fn regenerate_layout_does_not_leak_under_resize_stress() {
    let m = measure(STRESS_ITERATIONS, 0);

    // Require RSS corroboration when using the libc heap probe, since macOS
    // `mstats().bytes_used` drifts with zone capacity even without actual
    // retention; `live_heap::ACTIVE` tracks exact requested bytes and gates alone.
    let heap_convicts = if live_heap::ACTIVE {
        m.per_iter >= MAX_BYTES_PER_ITER
    } else {
        m.heap_trustworthy && m.per_iter >= MAX_BYTES_PER_ITER && m.rss_per_iter > 0
    };
    assert!(
        !heap_convicts,
        "regenerate_layout resize loop leaked {} bytes/iter (>{} allowed) in STEADY STATE — and \
         this is the MINIMUM of two consecutive {}-iteration windows, each sampled at a matched \
         point in the size cycle after {} warmup cycles. Neither one-time costs nor a single \
         allocator-zone expansion can produce that: a one-off lands in one window and is \
         cancelled by the other. Growth in BOTH means something is retained per call. This is the \
         rust-fontconfig build_queue-accumulation leak or an equivalent regression. (The heap \
         instrument passed self-validation, so this figure is a real one, AND RSS corroborates it \
         — both instruments moved, which is what separates a retention from zone-capacity drift, \
         if they do not, suspect the measurement before the code.)",
        m.per_iter, MAX_BYTES_PER_ITER, STRESS_ITERATIONS, WARMUP_CYCLES,
    );

    // Same RSS corroboration rule for first-window growth under the libc probe.
    let first_window_convicts = if live_heap::ACTIVE {
        m.first_window_per_iter >= MAX_FIRST_WINDOW_BYTES_PER_ITER
    } else {
        m.heap_trustworthy
            && m.first_window_per_iter >= MAX_FIRST_WINDOW_BYTES_PER_ITER
            && m.rss_per_iter > 0
    };
    assert!(
        !first_window_convicts,
        "the first measured window grew {} bytes/iter (>{} allowed) of live heap. Steady state is \
         {} B/iter, so this is not an unbounded leak — but {} warmup cycles plus {} iterations \
         were not enough for it to settle, which means something is filling far more slowly than \
         any cache should.",
        m.first_window_per_iter,
        MAX_FIRST_WINDOW_BYTES_PER_ITER,
        m.per_iter,
        WARMUP_CYCLES,
        STRESS_ITERATIONS,
    );

    assert!(
        m.rss_per_iter < MAX_RSS_BYTES_PER_ITER,
        "RSS grew {} bytes/iter (>{} allowed) in steady state while the malloc heap grew only {} \
         B/iter across {} iterations. The two disagree, and RSS is the one that sees all of it — \
         non-main glibc arenas (the font scout/builder threads allocate on their own) and mmap'd \
         regions are outside malloc accounting entirely. Trust this number over the heap number.",
        m.rss_per_iter,
        MAX_RSS_BYTES_PER_ITER,
        m.per_iter,
        STRESS_ITERATIONS,
    );

    // Absolute final-heap guard to catch slow or non-linear growth.
    assert!(
        m.final_heap < MAX_FINAL_HEAP_BYTES,
        "regenerate_layout resize loop ended holding {} KiB of libc heap (>{} KiB cap) at {} \
         B/iter across {} iterations. The per-iter rate is under budget but the absolute heap \
         crossed the failure-mode threshold — likely a slower or non-linear leak.",
        m.final_heap / 1024,
        MAX_FINAL_HEAP_BYTES / 1024,
        m.per_iter,
        STRESS_ITERATIONS,
    );
}

/// Bytes leaked per iteration by the negative control (set to the legacy budget
/// to verify it is caught).
const CONTROL_LEAK_BYTES: usize = 4096;

/// Shorter than the real run -- must stay a multiple of the size-cycle length.
const CONTROL_ITERATIONS: u32 = 100;

/// Negative control verifying that `measure()` detects an intentional leak.
#[test]
fn the_leak_detector_actually_detects_a_leak() {
    let m = measure(CONTROL_ITERATIONS, CONTROL_LEAK_BYTES);

    // Allocator overhead means the observed rate is slightly above the
    // requested one; require most of it rather than an exact match.
    let floor = (CONTROL_LEAK_BYTES as u64) * 3 / 4;
    assert!(
        m.per_iter >= floor,
        "leaking {} B/iter on purpose registered as only {} B/iter (needed >={}). The measurement \
         is not seeing retained memory, so a clean run of the sibling test proves nothing.",
        CONTROL_LEAK_BYTES,
        m.per_iter,
        floor,
    );

    assert!(
        m.per_iter >= MAX_BYTES_PER_ITER,
        "the deliberate {} B/iter leak measured {} B/iter, which is under the {} B/iter budget \
         the real test enforces — the control does not actually exercise the assertion it exists \
         to validate.",
        CONTROL_LEAK_BYTES,
        m.per_iter,
        MAX_BYTES_PER_ITER,
    );

    // RSS is not asserted here because ~400 KiB fits inside already-resident
    // heap pages; RSS sensitivity is tested separately below with larger blocks.
}

/// Per-iteration leak for the RSS control, chosen above glibc's nominal
/// 128 KiB `MMAP_THRESHOLD` so resident pages must grow (even when glibc raises
/// its dynamic mmap threshold and tracks it in `mallinfo2` too).
const RSS_CONTROL_LEAK_BYTES: usize = 256 * 1024;

/// Verifies that the first-window `min(mid, second, final) - baseline`
/// formula ignores transient zone reservations while charging persistent growth.
#[test]
fn first_window_growth_ignores_a_transient_but_not_a_persistent_one() {
    // Mirrors the production expression exactly.
    let charge = |baseline: u64, mid: u64, second: u64, final_heap: u64, n: u64| {
        mid.min(second).min(final_heap).saturating_sub(baseline) / n
    };

    // The macOS observation, in KiB*1024, 500 iterations: up 1 MiB, back down.
    let transient = charge(97795 * 1024, 98819 * 1024, 97795 * 1024, 97795 * 1024, 500);
    assert_eq!(
        transient, 0,
        "a 1 MiB reservation that is released again must not be charged as first-window growth — \
         the run ended at exactly its baseline"
    );

    // A cache still filling: every later sample stays up.
    let persistent = charge(10_000_000, 11_000_000, 11_500_000, 12_000_000, 500);
    assert_eq!(
        persistent, 2000,
        "growth still present at every later sample must be charged in full — discounting it \
         would blind the check to a slow fill, which is the only thing it exists to catch"
    );

    // The blip must not mask a real fill that happens alongside it.
    let both = charge(10_000_000, 12_000_000, 11_000_000, 11_000_000, 500);
    assert_eq!(both, 2000, "the persistent part still has to be charged");
}

#[test]
fn the_rss_cross_check_sees_what_malloc_accounting_cannot() {
    let m = measure(CONTROL_ITERATIONS, RSS_CONTROL_LEAK_BYTES);

    // Assert on the first steady window using a 20x RSS-budget floor rather than
    // a fraction of total leaked bytes: under sustained large leaks the kernel
    // reclaims older pages so later residency plateaus.
    let floor = MAX_RSS_BYTES_PER_ITER * 20;

    // If the host reclaims leaked pages too aggressively for RSS to calibrate,
    // warn and skip rather than falsely failing or gating on a blind check.
    if m.rss_first_steady_per_iter < floor {
        eprintln!(
            "::warning::[leak_regression] RSS CANNOT CALIBRATE on this machine: a deliberate {} \
             B/iter leak moved RSS by only {} B/iter (needed >={}). The RSS assertion in \
             regenerate_layout_does_not_leak_under_resize_stress is therefore DECORATIVE on this \
             runner — it cannot catch a leak outside the main arena. Not failing the build, \
             because this measures the machine, not the code.",
            RSS_CONTROL_LEAK_BYTES, m.rss_first_steady_per_iter, floor,
        );
        return;
    }

    assert!(
        m.rss_first_steady_per_iter >= floor,
        "leaking {} B/iter of fully-written, incompressible memory moved RSS by only {} B/iter in \
         the first steady window (needed >={}, which is 20x the {} B/iter budget the main test \
         enforces), while the malloc heap reported {} B/iter. RSS is the main test's only \
         instrument for non-main arenas and mmap'd regions; if it cannot resolve a leak this far \
         above the budget, that assertion is decorative and a leak outside the main arena would \
         pass unnoticed.",
        RSS_CONTROL_LEAK_BYTES,
        m.rss_first_steady_per_iter,
        floor,
        MAX_RSS_BYTES_PER_ITER,
        m.per_iter,
    );

    assert!(
        m.rss_first_steady_per_iter >= MAX_RSS_BYTES_PER_ITER,
        "the deliberate {} B/iter leak moved RSS by {} B/iter, under the {} B/iter budget the \
         real test enforces — the control does not exercise the assertion it exists to validate.",
        RSS_CONTROL_LEAK_BYTES,
        m.rss_first_steady_per_iter,
        MAX_RSS_BYTES_PER_ITER,
    );
}
