//! AzCalculator: the calculator of the Azlin apps (the plan:
//! azul-apps/planning/core/calculator.md). One window that grows with its
//! size: the small standard calculator, the programmer one when it is
//! widened, the graphing one (scientific keys over a graph of the typed
//! functions, the expression typeset) when it is large.
//!
//! The model is plain Rust, tested without a window:
//! - [`num`]: exact decimals (bigdecimal), formatting;
//! - [`expr`]: tokens, the precedence parser, the decimal and integer evaluators;
//! - [`programmer`]: word sizes, bases, shifts, rotates, the bit field;
//! - [`calc`]: the input model (what a key does, what a typed character does);
//! - [`typing`]: the names a user types (`sqrt`, `sin`, `pi`, `x`, `xor`);
//! - [`graph`]: the graph's viewport, ticks, `f64` functions and their curves;
//! - [`units`]: the converter's table;
//! - [`datecalc`]: date differences and date arithmetic;
//! - [`history`]: `calculator/history.jsonl` and the memory.
//!
//! The window on top of it (azul + azlin-appkit): [`ui`] (the views, the
//! keyboard), [`keypad`], [`graphview`], [`mathview`] (the typeset
//! expression) and [`look`] (the four looks: flat and flora, light and dark).

pub mod calc;
pub mod datecalc;
/// The ops of the scenario files and the debug server (typed calculations, the sample history).
pub mod e2e_ops;
pub mod expr;
pub mod graph;
pub mod history;
/// The DOM ids and classes (`__azcalc_` prefix), each defined once.
pub mod ids;
mod l10n;
#[cfg(test)]
mod l10n_tests;
/// The decimal and the grouping mark of the window's language.
pub mod marks;
pub mod num;
pub mod programmer;
pub mod typing;
pub mod units;

/// The graphing view's functions and plot.
pub mod graphview;
/// The keypads and their keys.
pub mod keypad;
/// The face of the characters Garamond lacks.
pub mod math_face;
/// The themed styles of every part.
pub mod look;
/// The expression typeset as nested boxes.
pub mod mathview;
/// The window (azul's UtilityShell, the views, the settings page).
pub mod ui;

/// Starts AzCalculator (the switches are read from the command line).
pub fn start() {
    ui::start();
}

/// The Android entry: the loaded library's constructor starts the app (the other phone apps do the same).
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start();
}
