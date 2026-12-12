//! azproxy, the mini PageProxy: the program that serves the newest verified version of a `.sdt` file as
//! plain static HTTP. See `azproxy help`, and `libs/sdt/CUT.md` for the format it reads.

#![forbid(unsafe_code)]

pub mod args;
pub mod config;
pub mod limits;
pub mod place;
pub mod strict;
