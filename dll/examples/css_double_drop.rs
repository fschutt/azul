//! Regression repro for the `CssPropertyCachePtr` double-drop (issue #15).
//!
//! Dropping `AzStyledDom` runs `AzStyledDom_delete` (freeing the inner `CssPropertyCache` box)
//! before compiler drop glue drops `css_property_cache: AzCssPropertyCachePtr` on the same memory.
//! `ManuallyDrop` and `run_destructor` gating in `core/src/prop_cache.rs` prevent a double free;
//! looping 200,000 times verifies the allocator does not abort.
//!
//! Run: `cargo run --release -p azul-dll --example css_double_drop --features link-static`

use azul::prelude::StyledDom;

fn main() {
    let n: usize = 200_000;
    for _ in 0..n {
        // `StyledDom::default()` allocates a `CssPropertyCachePtr` (a boxed
        // `CssPropertyCache`). Dropping the `AzStyledDom` wrapper exercises the
        // double-drop path described above.
        let s = StyledDom::default();
        core::hint::black_box(&s);
        drop(s);
    }
    println!(
        "OK: created + dropped {} StyledDom (AzStyledDom) with no double-free",
        n
    );
}
