//! The Haskell binding builds with the transformers that GHC 9.4 ships (0.5.6): the cabal file accepts it, and the facade defines
//! `hoistMaybe` itself where transformers has not got it yet (it came with 0.6), so the Ubuntu 22.04 and 24.04 compilers need no
//! package from Hackage.

/// `azul.cabal` as `codegen all` wrote it.
fn cabal() -> String {
    super::super::bug_classes::generated("haskell/azul.cabal")
}

/// The facade `Azul` as `codegen all` wrote it.
fn facade() -> String {
    super::super::bug_classes::generated("haskell/src/Azul.hs")
}

#[test]
fn the_cabal_file_accepts_the_transformers_of_ghc_9_4() {
    let cabal = cabal();
    assert!(cabal.contains("transformers >= 0.5.6 && < 0.7"), "{}", cabal);
}

#[test]
fn the_facade_imports_hoist_maybe_only_where_transformers_has_it() {
    let facade = facade();
    assert!(facade.contains("{-# LANGUAGE CPP #-}"));
    let import = "#if MIN_VERSION_transformers(0,6,0)\n\
        import Control.Monad.Trans.Maybe (MaybeT(..), runMaybeT, hoistMaybe)\n\
        #else\n\
        import Control.Monad.Trans.Maybe (MaybeT(..), runMaybeT)\n\
        #endif\n";
    assert!(facade.contains(import));
}

#[test]
fn the_facade_defines_hoist_maybe_for_transformers_before_0_6() {
    let facade = facade();
    let define = "#if !MIN_VERSION_transformers(0,6,0)\n\
        -- | An empty result ends the handler, as in transformers 0.6 and later.\n\
        hoistMaybe :: Applicative m => Maybe b -> MaybeT m b\n\
        hoistMaybe = MaybeT . pure\n\
        #endif\n";
    assert!(facade.contains(define));
    assert_eq!(facade.matches("\nhoistMaybe ::").count(), 1);
}
