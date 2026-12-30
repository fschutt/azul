//! What the system asks AzDrive to open: a click on `azlin://203.0.113.7:12611/<key>?map=<root key>` in a mail, or a code that the camera of a
//! phone has read. Such an address of a storage, or of an account on it, goes into the page Add drive > Other storage
//! ([`crate::add_flow::open_storage`]). A link that somebody has sent, `azlin://drive/l/<id>#<key>`, gets a window of its own
//! ([`crate::link_window`]).
//!
//! The scheme is shared by all Azlin apps, and only Android looks at what stands after it. So a link of another app can arrive here:
//! `azlin://meet/...` is AzMeet's, and it is left alone with a line in the log.

use azlin_client::first::{AzlinText, NotRead};
use azul::{dialog::OpenedKind, prelude::*};

use crate::with_state;

/// The open handler of the app. The window sets it once, when it is made.
pub(crate) extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(request) = info.get_open_request().into_option() else {
        return Update::DoNothing;
    };
    let urls = request.items.as_ref().iter().filter(|item| matches!(item.kind, OpenedKind::Url));
    if let Some(link) = urls.clone().filter_map(|item| crate::link_window::link_in(item.text.as_str())).last() {
        return with_state(&mut data, &mut info, |_, _, s| crate::link_window::open(s, link));
    }
    let Some(address) = urls.filter_map(|item| address_in(item.text.as_str())).last() else {
        eprintln!("[azdrive] not opened: what arrived is no address of a storage");
        return Update::DoNothing;
    };
    with_state(&mut data, &mut info, |_, _, s| crate::add_flow::open_storage(s, &address))
}

/// The address of a storage or of an account that `text` is, as the page shows it. An address that is not whole counts too: the page says
/// what is missing.
fn address_in(text: &str) -> Option<String> {
    let text = text.trim();
    match AzlinText::read(text) {
        Ok(AzlinText::Storage(_) | AzlinText::Account(_) | AzlinText::Person(_) | AzlinText::Invited(_)) => {
            Some(text.to_string())
        }
        Ok(AzlinText::App(_)) => None,
        Err(NotRead::NoKey | NotRead::NoRoot | NotRead::OddField | NotRead::BadAddress) => Some(text.to_string()),
        Err(NotRead::OtherText | NotRead::TooLong | NotRead::Broken | NotRead::Unknown | NotRead::Empty) => None,
    }
}

#[cfg(test)]
#[path = "opened_test.rs"]
mod tests;
