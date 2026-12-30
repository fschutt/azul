//! What AzDrive tells the person about the servers of a storage: that one is silent, and that it is back.
//!
//! While AzDrive runs, the storage client asks each server every 45 seconds (`azlin_client::Client::watch`) and writes what
//! it finds on a board. The timer of the window reads the boards ([`Boards`]). A server counts as silent by the rule in
//! `azlin_contract::silent`, the same for AzWorkspace and `azdrive storage check`: a computer without a network calls no
//! server silent.
//!
//! An answer says that a server is there. Whether its disks are full or broken it tells only the operator, so no text here
//! says that a server is well.
//!
//! On stdout, for scripts: `AZDRIVE_SERVER_SILENT <storage> <server>`, `AZDRIVE_SERVER_BACK <storage> <server>`,
//! `AZDRIVE_SERVERS_NONE <storage>` and `AZDRIVE_SERVERS_AGAIN <storage>`.

use azlin_client::{Boards, NodeAt, Standing};
use azlin_contract::silent::{Miss, News, Verdict};
use azul::{notification::Notification, prelude::*};
use azul_appkit::l10n::{translate_text, Phrase, Text};

/// A notification of the system.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Notice {
    /// The same for "silent" and "back" of one server, so that the second replaces the first.
    id: String,
    body: Text,
    /// The line on stdout.
    marker: String,
}

/// Posts what is new since the last call. The timer of the window calls it.
pub(crate) fn notify(info: &mut CallbackInfo, boards: &Boards) {
    for notice in notices(boards) {
        println!("{}", notice.marker);
        let body = translate_text(info, &notice.body);
        info.post_notification(Notification::create(notice.id, "AzDrive").with_body(body));
    }
}

fn notices(boards: &Boards) -> Vec<Notice> {
    let news = boards.take_news().into_iter();
    news.map(|(storage, news)| notice(&storage, &news))
        .collect()
}

fn notice(storage: &str, news: &News<NodeAt>) -> Notice {
    let of_server = |at: &NodeAt, marker: &str| Notice {
        id: format!("azdrive-server-{storage}-{}", at.id),
        body: said(news),
        marker: format!("{marker} {storage} {at}"),
    };
    let of_all = |marker: &str| Notice {
        id: format!("azdrive-servers-{storage}"),
        body: said(news),
        marker: format!("{marker} {storage}"),
    };
    match news {
        News::Silent(at, _) => of_server(at, "AZDRIVE_SERVER_SILENT"),
        News::Back(at) => of_server(at, "AZDRIVE_SERVER_BACK"),
        News::NobodyAnswers(_) => of_all("AZDRIVE_SERVERS_NONE"),
        News::SomebodyAnswers => of_all("AZDRIVE_SERVERS_AGAIN"),
    }
}

/// The words for the person.
fn said(news: &News<NodeAt>) -> Text {
    let named = |key: &'static str, at: &NodeAt| {
        let phrase = Phrase::new(key).arg("server", at.short_id());
        phrase.arg("address", at.address.to_string()).into()
    };
    match news {
        News::Silent(at, Miss::NoAnswer) => named("azdrive-server-silent", at),
        News::Silent(at, Miss::NoProof) => named("azdrive-server-no-proof", at),
        News::Back(at) => named("azdrive-server-back", at),
        News::NobodyAnswers(Miss::NoAnswer) => Text::key("azdrive-servers-none"),
        News::NobodyAnswers(Miss::NoProof) => Text::key("azdrive-servers-no-proof"),
        News::SomebodyAnswers => Text::key("azdrive-servers-again"),
    }
}

/// The words of the status line for a drive of this storage. `None`: there is nothing to say.
pub(crate) fn status(boards: &Boards, storage: &str) -> Option<Text> {
    let Standing { verdict, servers } = boards.standing(storage)?;
    match verdict {
        Verdict::NobodyAnswers(miss) => Some(said(&News::NobodyAnswers(miss))),
        Verdict::Silent(silent) => match silent.as_slice() {
            [(id, miss)] => servers
                .get(id)
                .map(|sign| said(&News::Silent(sign.at, *miss))),
            silent => {
                let phrase = Phrase::new("azdrive-servers-silent");
                Some(phrase.arg("count", silent.len()).into())
            }
        },
        // Without a network the drive itself says so. A server that missed one question has no line, and neither has one that
        // this network does not reach: the others answer.
        Verdict::NoNetwork | Verdict::NotYet | Verdict::NotAllAsked(_) | Verdict::AllAnswer => None,
    }
}

#[cfg(test)]
#[path = "server_watch_test.rs"]
mod tests;
