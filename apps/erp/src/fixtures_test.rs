//! What the window's tests share: the sample register as a state, the app on it.

use std::sync::Arc;

use azul::prelude::RefAny;
use azul_erp_core::{ErpDb, MemDb};
use chrono::NaiveDate;

use crate::{app::State, store, ui::Erp};

/// The day of every test: the sample's days are relative to it.
pub(crate) fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, 3).unwrap()
}

/// A state with the sample register, its writes still queued.
pub(crate) fn sampled_state() -> State {
    let mut state = State::new(today());
    state.load(&[]);
    let mut n = 0;
    let mut mint = move || {
        n += 1;
        format!("00000000-0000-4000-8000-{n:012}")
    };
    state.seed_sample(&mut mint);
    state
}

/// The app on the sample register: a desktop window, no kit behind it. The test holds the words:
/// `let _words = crate::l10n::in_english();` first (a guard bound in a helper drops when the helper returns).
pub(crate) fn erp() -> Erp {
    signed_in(Erp::new(RefAny::new(()), sampled_state(), false, (1280.0, 800.0)))
}

/// `erp` with an administrator at the window (a window that has opened its database and been
/// signed in to), as every screen's test starts.
pub(crate) fn signed_in(mut erp: Erp) -> Erp {
    let all = erp.state.catalog.all_permissions();
    erp.access.fixture_admin(all, today().and_hms_opt(9, 0, 0).unwrap());
    erp
}

/// The app with no record at all (a first launch).
pub(crate) fn empty_erp() -> Erp {
    let mut state = State::new(today());
    state.load(&[]);
    signed_in(Erp::new(RefAny::new(()), state, false, (1280.0, 800.0)))
}

/// Ids for the records a test makes: `00000000-0000-4000-8000-000000000001`, then on.
pub(crate) fn ids() -> impl FnMut() -> String {
    let mut n = 0;
    move || {
        n += 1;
        format!("00000000-0000-4000-8000-{n:012}")
    }
}

/// The real registry on the database in memory (a test that runs it is on `jobs::on_engine_stack`).
pub(crate) fn memdb() -> Arc<dyn ErpDb> {
    Arc::new(MemDb::new(crate::erp_data::registry().expect("the packed registry")).expect("the database"))
}

/// The record files of the old register: what an AzERP before the database wrote.
pub(crate) fn old_files() -> Vec<(String, Vec<u8>)> {
    let book = crate::sample::book(today(), &mut ids());
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    files.extend(book.categories.iter().map(store::write_of));
    files.extend(book.locations.iter().map(store::write_of));
    files.extend(book.assets.iter().map(store::write_of));
    files.extend(book.maintenance.iter().map(store::write_of));
    files.extend(book.checkouts.iter().map(store::write_of));
    files
}
