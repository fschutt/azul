//! Prints the `SystemStyle` detected at runtime by `App::create()`.
//!
//! Uses the internal `App` type directly rather than `AzSystemStyle_detect()`
//! (which only returns static defaults) without opening a window or starting an event loop.
//!
//! Run: `cargo run --release -p azul-dll --example system_style --features link-static`

use azul::desktop::app::App;
use azul_core::{refany::RefAny, resources::AppConfig};

fn main() {
    let app = App::create(RefAny::new(()), AppConfig::default());
    let style = &app.ptr.config.system_style;
    println!("===== azul detected SystemStyle =====");
    println!("{:#?}", style);
}
