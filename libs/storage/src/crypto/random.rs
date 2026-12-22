//! The random source of the system. In a browser (wasm32-unknown-unknown) there is none here: the module that opens a
//! link (`azlin-link-page`) makes no key and no nonce, and a call that wants one fails.

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) use azlin_drop::OsEntropy;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) use azul_crypto::rng::OsRng;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub(crate) use none::{OsEntropy, OsRng};

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod none {
    /// No random source.
    pub(crate) struct OsRng;

    impl azul_crypto::Rng for OsRng {
        fn fill(&mut self, _out: &mut [u8]) -> Result<(), azul_crypto::RngError> {
            Err(azul_crypto::RngError)
        }
    }

    /// No random source.
    pub(crate) struct OsEntropy;

    impl azlin_drop::Entropy for OsEntropy {
        fn fill(&mut self, _out: &mut [u8]) -> Result<(), azlin_drop::EntropyError> {
            Err(azlin_drop::EntropyError)
        }
    }
}
