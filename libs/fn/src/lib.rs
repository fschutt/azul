//! The side of a site in a server function that is a WebAssembly program of its own: a call comes in as one JSON value and one goes back.
//!
//! ```no_run
//! use azlin_fn::{serve, variable, Refused};
//! use serde_json::json;
//!
//! fn main() {
//!     serve(|call| match call.function.as_str() {
//!         "checkout_begin" => {
//!             let Some(cart) = call.input["cart"].as_str().filter(|cart| !cart.is_empty()) else {
//!                 return Err(Refused("The cart is empty.".to_string()));
//!             };
//!             let key = variable!(call, "PAY_KEY")?;
//!             Ok(json!({ "order": format!("{cart}-{}", key.len()) }))
//!         }
//!         _ => Err(call.no_such_function()),
//!     });
//! }
//! ```
//!
//! The site names the program in `azproxy.json` (`"code": "files/server/pay.wasm::checkout_begin"`) and builds it with
//! `cargo build --release --target wasm32-wasip1`. The proxy has checked the input and who may call before the program hears of it, and it looks at the answer
//! before the visitor gets it.
//!
//! - The program runs for ONE call and ends: a `static` holds nothing of the call before. It is started ahead of the call, so what stands in `main` before
//!   [`serve`] costs no visitor time.
//! - What the program prints is for the log of the site, on both outputs.
//! - The program has a `/tmp` in its memory and sees the files of its version under `/app`, which it cannot change.
//! - It has the network that `reach` of the function names, and [`connect`] is the way there. With the feature `https` there is a client for HTTPS, `Https`.

use std::collections::BTreeMap;

use serde_json::Value;

#[cfg(feature = "https")]
mod https;
mod network;
mod wire;

#[cfg(feature = "https")]
pub use https::Https;
pub use network::{connect, connect_to};
#[cfg(feature = "https")]
pub use ureq;
pub use wire::serve;
pub use Wrong::{Failed, Refused};

/// One call.
#[derive(Clone)]
pub struct Call {
    /// The name that a page calls, as `checkout.begin`.
    pub name: String,
    /// What `code` has behind `::`, as `checkout_begin`.
    pub function: String,
    /// The fields of `input`, checked by the proxy: a JSON object with these and no others. Empty for a webhook.
    pub input: Value,
    /// Who asks, as the proxy has read it from the token of the visitor. Empty for one who is not signed in.
    pub identity: Value,
    /// What the other server sent, when this is a webhook.
    pub hook: Option<Hook>,
    /// The host name of the site.
    pub site: String,
    /// The number of the version that runs.
    pub version: u64,
    variables: BTreeMap<String, String>,
}

/// Without the values of the variables: a call that is printed is a line in the log.
impl std::fmt::Debug for Call {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Call").field("name", &self.name).field("function", &self.function).field("input", &self.input).field("variables", &self.variables.keys()).finish_non_exhaustive()
    }
}

/// What a webhook got: the body byte for byte, because a signature is made over it, and the headers that `hook` of the function names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hook {
    pub body: Vec<u8>,
    headers: BTreeMap<String, String>,
}

impl Hook {
    /// The header `name`, in capitals or not.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_ascii_lowercase()).map(String::as_str)
    }
}

/// Why a call has no answer. Every error of the standard library becomes one with `?`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wrong {
    /// The function says no. The visitor sees the sentence.
    Refused(String),
    /// Something went wrong. The sentence is a line in the log, and the visitor hears only that it did not work.
    Failed(String),
}

impl<E: std::error::Error> From<E> for Wrong {
    fn from(error: E) -> Wrong {
        let mut text = error.to_string();
        let mut cause = error.source();
        while let Some(why) = cause {
            text.push_str(": ");
            text.push_str(&why.to_string());
            cause = why.source();
        }
        Failed(text)
    }
}

impl Call {
    /// For the last arm of the `match` over [`Call::function`]: `azproxy.json` names a function that the program does not have.
    #[must_use]
    pub fn no_such_function(&self) -> Wrong {
        Failed(format!("the program has no function {}, which azproxy.json names for {}", self.function, self.name))
    }

    /// Not for the code of a site, which writes [`variable!`]: that also notes the name for the packager.
    ///
    /// # Errors
    ///
    /// [`Failed`] with the name, when the function does not have the variable. There is no empty text for it: a signature that is made with an empty key
    /// looks like a good one.
    #[doc(hidden)]
    pub fn variable_noted(&self, name: &str) -> Result<&str, Wrong> {
        self.variables.get(name).map(String::as_str).ok_or_else(|| Failed(format!("the variable {name} is not in the env of {} in azproxy.json", self.name)))
    }
}

/// The value of a variable or a secret of this function: `variable!(call, "PAY_KEY")?`. The function has the ones that its `env` in `azproxy.json` names and
/// no others.
///
/// The name is also written into the section `azl.env` of the program. `azproxy package` reads it there and says which name no function has, before a visitor
/// meets it.
#[macro_export]
macro_rules! variable {
    ($call:expr, $name:literal) => {{
        #[cfg(target_family = "wasm")]
        const _: () = {
            const LINE: &str = concat!($name, "\n");
            #[used]
            #[link_section = "azl.env"]
            static NOTED: [u8; LINE.len()] = $crate::bytes_of(LINE);
        };
        $crate::Call::variable_noted(&$call, $name)
    }};
}

/// The bytes of a text as a value of its own, for [`variable!`]: a section of the program holds no reference to a text elsewhere.
#[doc(hidden)]
#[must_use]
pub const fn bytes_of<const N: usize>(text: &str) -> [u8; N] {
    let from = text.as_bytes();
    let mut to = [0u8; N];
    let mut at = 0;
    while at < N {
        to[at] = from[at];
        at += 1;
    }
    to
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
