//! Tests of the facade: the layout of its types, the methods of its handles and what they do.
//!
//! `layout` and `surface` build with and without the engine. `behaviour` needs the engine.

#[cfg(feature = "engine")]
mod account;
#[cfg(feature = "engine")]
mod behaviour;
#[cfg(feature = "engine")]
mod custom;
mod layout;
#[cfg(feature = "engine")]
mod settings;
mod surface;
