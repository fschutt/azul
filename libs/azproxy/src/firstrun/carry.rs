//! How a server carries an order out: it hands it to the runner of the app, and notes how it went.

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::text::hex;
use azrun::{
    bridge::{Handed, Link},
    setup::Order,
};

use super::{lock, sealed_file, unseal, waiting, Do, For, Kept, Outcome, Stage, Why, KEEP_SECONDS};
use crate::{control, store::Store};

/// What the runner says about the live version of a site.
pub(crate) struct Stand<'a> {
    pub version: u64,
    /// `starting`, `unset`, `ready`, `failed` or `draining`.
    pub state: &'a str,
    /// The order it knows of (empty for none), how far it is, and the sentence; `None` for a version without a setup step.
    pub setup: Option<(&'a str, Stage, &'a str)>,
    /// Whether the site has a database that its relay hands to the app.
    pub has_relay: bool,
}

/// One look at the order that waits: hands it to the runner, and notes how it went. Returns the lines for the log.
pub(crate) fn follow(site: &Store, host: &str, link: &Link, stand: &Stand<'_>, now: u64) -> Vec<String> {
    let order = match waiting(site) {
        Kept::Nothing => return Vec::new(),
        Kept::Order(order) => order,
        Kept::Damaged => return vec![drop_damaged(site, host, now)],
        Kept::Unreadable(why) => return vec![format!("setup: {host}: the order that waits cannot be read: {why}")],
    };
    let (id, what) = (hex(&order.sealed.id), order.sealed.what);
    let end = |state: Stage, said: &str| match note(site, &id, what, state, said, now) {
        Ok(true) => vec![format!("setup: {host}: {}{}{}", state.word(), if said.is_empty() { "" } else { ": " }, said)],
        Ok(false) => Vec::new(),
        Err(failure) => vec![format!("setup: {host}: how it went cannot be written: {}", failure.message)],
    };
    // Beside an app that answers the runner keeps no order: one that another server was at, or whose database did not answer, is tried again.
    let again = stand.state == "ready" && matches!(stand.setup, Some((_, Stage::Waits(For::OtherServer | For::Look), _)));
    if let Some((_, state, said)) = stand.setup.filter(|(known, _, _)| *known == id && !again) {
        return end(state, said);
    }
    if now > order.issued.saturating_add(KEEP_SECONDS) {
        return end(Stage::Refused(Why::TooOld), "");
    }
    if what == Do::Password && stand.setup.is_none() && stand.state == "ready" {
        return end(Stage::Refused(Why::NoStep), "");
    }
    let is_ready_for_it = stand.setup.is_some() && match what {
        Do::Setup => matches!(stand.state, "unset" | "ready"),
        Do::Password => stand.state == "ready",
    };
    if !is_ready_for_it {
        return end(Stage::Waits(For::Version), "");
    }
    let wish = match unseal(site, host, &order.sealed) {
        Ok(wish) => wish,
        Err(why) => return end(Stage::Refused(Why::Seal), &why),
    };
    if wish.outside && !stand.has_relay {
        return end(Stage::Waits(For::Database), "");
    }
    let holder = match control::proxy_fingerprint(site) {
        Ok(holder) => holder,
        Err(failure) => return vec![format!("setup: {host}: {}", failure.message)],
    };
    let call = Order { site: host.to_string(), version: stand.version, id: id.clone(), what, holder, issued: order.issued, values: wish.values, secrets: wish.secrets };
    match link.set_up(&call) {
        Handed::Taken => end(Stage::Runs, ""),
        Handed::Refused(why) => end(Stage::Refused(Why::Call), &why),
        Handed::NotNow(why) => end(Stage::Waits(For::Version), &why),
        Handed::NoAnswer(why) => end(Stage::Waits(For::Runner), &why),
    }
}

/// Takes a damaged order away, and says so in the note of the last order: the owner gives it again.
fn drop_damaged(site: &Store, host: &str, now: u64) -> String {
    let dropped = lock(site).and_then(|_alone| {
        std::fs::remove_file(sealed_file(site)).map_err(|error| Failure::io("setup.sealed", &error))?;
        match Outcome::load(site) {
            Some(last) if !last.state.is_over() => Outcome { at: now, state: Stage::Refused(Why::Seal), said: "the file of the order was damaged: give the order again".to_string(), ..last }.write(site),
            Some(_) | None => Ok(()),
        }
    });
    match dropped {
        Ok(()) => format!("setup: {host}: the order that waited was damaged, and is gone"),
        Err(failure) => format!("setup: {host}: the order that waited is damaged: {}", failure.message),
    }
}

/// An order that was not carried out within a day goes, also on a server that does not run the app. Returns the line for the log.
pub(crate) fn expire(site: &Store, now: u64) -> Option<String> {
    let order = match waiting(site) {
        Kept::Order(order) if now > order.issued.saturating_add(KEEP_SECONDS) => order,
        // A look at the app says what is wrong with the file.
        Kept::Order(_) | Kept::Nothing | Kept::Damaged | Kept::Unreadable(_) => return None,
    };
    match note(site, &hex(&order.sealed.id), order.sealed.what, Stage::Refused(Why::TooOld), "", now) {
        Ok(_) => Some("setup: an order that nobody carried out within a day is gone".to_string()),
        Err(failure) => Some(format!("setup: an order that is over a day old cannot be taken away: {}", failure.message)),
    }
}

/// Writes how the order `id` stands, and removes it when it is over. Returns whether that is news. An order that came in the meantime is
/// left alone.
pub(super) fn note(site: &Store, id: &str, what: Do, state: Stage, said: &str, now: u64) -> Result<bool, Failure> {
    let _alone = lock(site)?;
    match waiting(site) {
        Kept::Order(order) if hex(&order.sealed.id) == id => {}
        Kept::Order(_) | Kept::Nothing | Kept::Damaged | Kept::Unreadable(_) => return Ok(false),
    }
    let before = Outcome::load(site);
    let is_news = before.as_ref().is_none_or(|before| before.id != id || before.state != state || before.said != said);
    if is_news {
        Outcome { at: now, id: id.to_string(), what, state, said: said.to_string() }.write(site)?;
    }
    if state.is_over() {
        std::fs::remove_file(sealed_file(site)).map_err(|error| Failure::io("setup.sealed", &error))?;
    }
    Ok(is_news)
}
