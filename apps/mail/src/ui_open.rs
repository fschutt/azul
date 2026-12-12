//! What the system asks AzMail to open (WP-F's `CallbackInfo::set_open_handler` and
//! `get_open_request`, one call in the main window's create callback): a `mailto:` link opens a
//! message window with the link's recipients, subject and body filled in ([`crate::mailto`] says
//! what a link may ask for). AzMail declares no document type in `scripts/demo_apps.toml` - a
//! `.eml` file has no window of its own to open in yet - so a file or a text that reaches the
//! handler anyway is answered with a notice and is never silently dropped.

use azul::{dialog::OpenedKind, prelude::*};
use azul_appkit::l10n::{t, t_args, Arg};

use crate::{mailto, ui_compose, with_app};

/// The most items of one request looked at (a share sheet can hand over many).
pub(crate) const MAX_ITEMS: usize = 8;

/// The open handler of the app: set once, in the main window's create callback.
pub(crate) extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(request) = info.get_open_request().into_option() else {
        return Update::DoNothing;
    };
    with_app(&mut data, |s, app| {
        let mut notice = None;
        for item in request.items.as_ref().iter().take(MAX_ITEMS) {
            notice = Some(match &item.kind {
                OpenedKind::Url => match mailto::parse(item.text.as_str()) {
                    Some(link) => {
                        ui_compose::open_mailto(s, &mut info, app.clone(), &link);
                        cut_notice(&link)
                    }
                    None => t("azmail-open-not-mail"),
                },
                OpenedKind::File => {
                    t_args("azmail-open-file", &[("name", Arg::from(item.name.as_str()))])
                }
                OpenedKind::Text => t("azmail-open-text"),
            });
        }
        if request.items.as_ref().len() > MAX_ITEMS {
            eprintln!(
                "[azmail] an open request of {} items: the first {MAX_ITEMS} were looked at",
                request.items.as_ref().len()
            );
        }
        if let Some(notice) = notice {
            s.notice = notice;
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The notice of a link that asked for more than a message takes (nothing when it did not).
fn cut_notice(link: &mailto::Mailto) -> String {
    if link.cut.is_empty() {
        return String::new();
    }
    eprintln!("[azmail] a mailto link was cut to the caps: {:?}", link.cut);
    t("azmail-mailto-cut")
}
