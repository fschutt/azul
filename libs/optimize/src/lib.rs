//! Makes the files of a website smaller, once, when it is packed. Bytes in, bytes out.
//!
//! [`picture::forms`] makes the AVIF and the WebP form of a picture. A form is given only when it is clearly smaller and nobody sees a
//! difference: for a picture without loss that nobody named for a page, WebP without loss is the only form.
//!
//! With the feature `site` there is [`site::Smaller`], which does it for the packager of `azlin-sdt` and keeps the results.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unreachable, clippy::todo, clippy::unimplemented))]

#[doc(hidden)]
pub mod avif;
#[doc(hidden)]
pub mod look;
pub mod picture;
pub mod place;
#[doc(hidden)]
pub mod read;
#[cfg(feature = "site")]
pub mod site;
pub mod text;
