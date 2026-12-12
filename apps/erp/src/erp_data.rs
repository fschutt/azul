//! The registry the app opens its database with: the schema, the registered statements and the
//! view files, packed into the binary by `azlin-erp-core`. One function, so that nothing else in
//! the app knows where the data comes from.

use azul_erp_core::Registry;

/// The registry of the packed data.
///
/// # Errors
///
/// The sentence of the loader when the packed data does not read (a build with a broken file).
pub fn registry() -> Result<Registry, String> {
    Registry::embedded().map_err(|e| e.to_string())
}
