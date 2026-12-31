//! What the Add drive dialog's buttons start, and what their jobs answer: a source's connection
//! test and its saving (the drives file without secrets, the keyring with them), Buy storage's
//! tier list, a test drive of a development token server, a checkout paid in the browser and
//! the wait for its drive - and the claims of the checkouts no dialog waits for any more: after
//! "Stop waiting" in the background, at every start (azlin-cloud-kit's `pending`: the checkouts and
//! their claim keys outlive AzDrive in the keyring). The dialog's data is `add_drive`, its view
//! `ui_add_drive`.
//!
//! Buy storage pays through the token server's payment options when it has them: a pill per
//! method, the consent, and azlin-pay's checkout machine ([`pay`]) - its effects run here: the
//! checkout (with the claim key, onto the keyring's list), the popover with the provider's page
//! in its web view, `prevent_default` for every navigation the policy cancels, the fields
//! page's commands, the system browser, the next surface of the same checkout, the abandon of
//! a checkout nobody pays, the wait for the drive. Then the claim flow takes over unchanged.
//!
//! A consumer cloud's form (Google Drive, Dropbox, OneDrive) has "Sign in": azul's
//! `AuthSession` opens the provider's page in the system browser (or the platform's sign-in
//! sheet) with a PKCE pair and a state of its own (`AuthPkce`), the redirect comes back to
//! [`on_sign_in_redirect`], its code is exchanged for tokens on a worker thread
//! (`Job::OAuthExchange`), and the refresh token lands in the form's secrets (`sign_in`).
//!
//! On stdout, for scripts: `AZDRIVE_ADD_PAGE <page>`, `AZDRIVE_TESTED ok|error`,
//! `AZDRIVE_SIGN_IN <scheme> <step>` (`waiting`, `exchanging`, `cancelled`, `timed-out`,
//! `unsupported`, `failed`, `no-client`), `AZDRIVE_SIGNED_IN <scheme> ok|error`,
//! `AZDRIVE_COUNTRY <code>` (the buyer's country declared), `AZDRIVE_TIERS <n>`,
//! `AZDRIVE_PILLS <method>:<provider> ...` (`-` for none: the v1 checkout; in the server's
//! order), `AZDRIVE_PAY_REFUSED` (the token server refused this buyer),
//! `AZDRIVE_CHECKOUT <checkout id>`, `AZDRIVE_PAY <state>`, `AZDRIVE_PAY_SURFACE <kind> <host>`,
//! `AZDRIVE_PAY_BLOCKED <host>`, `AZDRIVE_OPEN_BROWSER <host>`, `AZDRIVE_ABANDONED <checkout id>
//! ok|error`, `AZDRIVE_CLAIMED <checkout id> <drive id>`, `AZDRIVE_ADDED <drive id>`,
//! `AZDRIVE_PERIOD_TOKENS <checkout id> <drive id> <count>`, `AZDRIVE_PERIOD_REDEEMED <drive id>
//! <count> <until>`. No secret,
//! no cardholder name and no payment page address is printed - hosts only.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use azcloud_kit::{
    operators::OperatorProblem,
    pending::{Abandoned, Claimed, Finished, Receipted, Recorded},
    PendingCheckout, Tiers,
};
use azul::{
    css::DarkLightMode,
    prelude::*,
    str::String as AzString,
    url::{
        AuthCodeStatus, AuthPkce, AuthRequest, AuthSession, AuthSessionResult,
        AuthSessionStatus,
    },
};
use azul_appkit::l10n::{self, t, t_args, Arg, Phrase, Text};
use azul_pay::{
    machine::Notice,
    offer::{Offer, OfferContext},
    AbandonOutcome, Effect, Event, Method, SecretUrl, State as PayState,
};
use azul_storage::{
    config::{self, DriveEntry, DrivesFile},
    oauth::Tokens,
    DriveError,
};

use crate::{
    add_drive::{AddDialog, AddPage, BuyStep, OfferState, TiersState},
    countries,
    browse::Place,
    go, ids,
    jobs::{BoughtDrive, Job, OptionsFailed, PayVia, StartFailed, Started, TiersFailed},
    keyring,
    operators::{OperatorDone, OperatorEvent, OperatorWork, Row},
    refresh_disks,
    renewals::{bought_text, month_due_at_once, Takes},
    sign_in::{self, PendingSignIn},
    spawn, with_state, DriveState, KeyringCall, KeyringOp, Popup, Slot,
};
#[cfg(feature = "encryption")]
use crate::storage_page::{StorageDone, StorageEvent};

/// What a button or a tile of the dialog asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AddEvent {
    ChooseBuy,
    ChooseConnect,
    Back,
    /// A source of the Sources page.
    Service(&'static str),
    /// A tier of Buy storage.
    Tier(usize),
    /// Buy storage's "Pay yearly".
    Yearly,
    /// "Try again" after the tier list failed.
    RetryTiers,
    /// "Try again" after the payment options failed.
    RetryOptions,
    /// "Notify me" for the closed tier of the list at this index.
    WaitForTier(usize),
    Test,
    /// A consumer cloud's "Sign in".
    SignIn,
    Save,
    Cancel,
    CreateTestDrive,
    Buy,
    StopWaiting,
    /// A payment pill (its method).
    Pill(Method),
    /// The pill's other provider (an index of the offer's providers).
    PillProvider(usize),
    /// "Change" beside Buy storage's country: the country picker again.
    ChangeCountry,
    /// A country of the picker's list.
    PickCountry(&'static str),
    /// The picker's Continue: the picked country is declared (and remembered).
    ConfirmCountry,
    /// The order's consent.
    Consent,
    /// The popover's Pay.
    PayConfirm,
    /// "Open in browser instead" (the popover), "Open page again" (waiting for the browser).
    OpenInBrowser,
    /// The popover's close button.
    ClosePopover,
    /// "Check again" after the dialog stopped waiting.
    CheckAgain,
    /// Buy storage's "Redeem voucher".
    VoucherPage,
    /// The voucher page's Redeem.
    RedeemVoucher,
    /// "Pick up a paid drive with a claim code" (the first page).
    ClaimCodePage,
    /// The claim code page's Pick up.
    PickUp,
    /// "Pay with cash by post" (the token server's tier list names cash, no pill offers it).
    PayCash,
    /// The page "Storage operators".
    OperatorsPage,
    /// "Other storage".
    #[cfg(feature = "encryption")]
    StoragePage,
    /// "New drive" at the storage operator with this id.
    BuyAt(String),
}

/// The open dialog, if the popup is it.
fn dialog(s: &mut DriveState) -> Option<&mut AddDialog> {
    match s.popup.as_mut() {
        Some(Popup::AddDrive(dialog)) => Some(dialog),
        _ => None,
    }
}

/// The open dialog, to read.
fn dialog_ref(s: &DriveState) -> Option<&AddDialog> {
    match s.popup.as_ref() {
        Some(Popup::AddDrive(dialog)) => Some(dialog),
        _ => None,
    }
}

/// The open dialog with the serial `serial` (a job's answer for an older one finds none).
fn dialog_of(s: &mut DriveState, serial: u64) -> Option<&mut AddDialog> {
    dialog(s).filter(|d| d.serial == serial)
}

fn print_page(d: &AddDialog) {
    println!("AZDRIVE_ADD_PAGE {}", d.page_line());
}

/// Opens the dialog on its two choices, with the buyer's declared country (the one remembered on
/// this computer; `AZLIN_COUNTRY` only in a test build) or - for Buy storage's first question -
/// the guess from the window's locale, then the system's.
pub(crate) fn open(s: &mut DriveState) {
    s.popups_opened += 1;
    let mut d = AddDialog::new(s.popups_opened);
    let env = |name: &str| std::env::var(name).ok();
    // The buyer's VAT country comes from the buyer: what they declared and this computer
    // remembers. A variable of the environment names it only in a test build (X-AR5b-24).
    d.country =
        countries::declared_country(s.settings.residence_country.as_deref()).unwrap_or_default();
    let first = if d.country.is_empty() {
        countries::guess(&l10n::locale(), env)
    } else {
        Some(d.country.clone())
    };
    d.country_pick = first.as_deref().and_then(countries::listed);
    // A checkout whose payment may be under way: a new order asks about it first.
    d.take_open_order(&s.in_flight);
    print_page(&d);
    s.popup.open(Popup::AddDrive(d));
    // The unfinished checkouts are on the keyring's list: the person entered the flow that needs
    // them, so the claims look at them now (`lifecycle::drain` starts them after this action) -
    // not at the start.
    s.lifecycle.want_claims();
}

/// Opens Buy storage for the next months of the drive `renew` (Renew): on its tier, any other
/// tier a change of its tier; the payer's country as a new order has it.
pub(crate) fn open_renewing(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    renew: crate::renewals::RenewFor,
) {
    // The next months are bought where the drive is.
    let operator = match operator_of_drive(s, &renew.drive_id) {
        Ok(operator) => operator,
        Err(why) => {
            s.error(why);
            return;
        }
    };
    open(s);
    let Some(Popup::AddDrive(d)) = s.popup.take() else {
        return;
    };
    let mut renewing = AddDialog::renewing(d.serial, renew);
    renewing.set_operator(operator);
    renewing.country = d.country;
    renewing.country_pick = d.country_pick;
    renewing.take_open_order(&s.in_flight);
    renewing.choose_buy();
    print_page(&renewing);
    let on_buy = renewing.page == AddPage::Buy;
    s.popup.open(Popup::AddDrive(renewing));
    if on_buy {
        load_tiers(info, app, s, false);
    }
}

/// The storage operator of the drive `drive_id` (its id at the token server) for Buy storage; `None`: Azlin.
///
/// # Errors
///
/// It is one that this computer cannot ask: the sentence.
fn operator_of_drive(s: &DriveState, drive_id: &str) -> Result<Option<Row>, Text> {
    let id = s
        .slots
        .iter()
        .find(|slot| slot.entry.azlin() == Some(drive_id))
        .and_then(|slot| slot.entry.operator());
    match id {
        None => Ok(None),
        Some(id) => match s.keyrings.operators().get(id) {
            Some(operator) => Ok(Some(Row::of_drive(&operator))),
            None => Err(crate::way::problem_text(&OperatorProblem::NotAdded { id: id.to_string() })),
        },
    }
}

/// Buy storage sells for `operator` from now on (`None`: Azlin). The answers of the one before are an older dialog's
/// then: no price and no payment page of one operator shows as another's.
fn sell_for(s: &mut DriveState, operator: Option<Row>) {
    if dialog_ref(s).map_or(true, |d| d.busy() || d.operator == operator) {
        return;
    }
    s.popups_opened += 1;
    let serial = s.popups_opened;
    let open = s.in_flight.clone();
    if let Some(d) = dialog(s) {
        d.serial = serial;
        d.set_operator(operator);
        d.take_open_order(&open);
    }
}

// ==== Storage operators ====

/// What a button of the page "Storage operators" does.
pub(crate) fn operators(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, event: OperatorEvent) {
    let drives: Vec<(String, String)> =
        s.slots.iter().filter_map(|slot| Some((slot.entry.operator()?.to_string(), slot.name()))).collect();
    // A number of its own: the seller may change while the work runs, and its answer is the page's all the same.
    s.popups_opened += 1;
    let serial = s.popups_opened;
    let Some(d) = dialog(s) else {
        return;
    };
    if let Some(work) = d.operators.on(event, &drives) {
        d.operators.serial = serial;
        spawn(info, app, s, Job::Operators { serial, work });
    }
}

// ==== Other storage ====

/// What a button of the page "Other storage" does.
#[cfg(feature = "encryption")]
pub(crate) fn storage(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, event: StorageEvent) {
    if let StorageEvent::Pay(event) = &event {
        crate::pay_page::keeps_country(info, app, s, event);
    }
    let known = s.settings.storages.clone();
    let lives_in = crate::pay_page::lives_in(s);
    let Some(d) = dialog(s) else {
        return;
    };
    (d.storage.lives_in, d.storage.language) = (lives_in, azul_appkit::l10n::locale());
    if let Some(work) = d.storage.on(event, &known) {
        storage_work(info, app, s, work);
    }
}

/// Gives `work` to a worker. From now on its answer is the one that the page waits for.
#[cfg(feature = "encryption")]
fn storage_work(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, work: crate::storage_page::StorageWork) {
    s.popups_opened += 1;
    let serial = s.popups_opened;
    let Some(d) = dialog(s) else {
        return;
    };
    d.storage.serial = serial;
    let talk = d.storage.talk();
    spawn(info, app, s, Job::Storage { serial, work, talk });
}

/// The system opened the address of a storage, or of an account there. The page "Other storage" shows it in its field, and nobody is asked
/// before the person presses the button: a stranger can send her any address.
///
/// Another dialog stays as it is, and the page comes after it.
#[cfg(feature = "encryption")]
pub(crate) fn open_storage(s: &mut DriveState, address: &str) {
    let opened = || StorageEvent::Pick(azlin_client::first::Event::Opened(address.to_string()));
    let known = s.settings.storages.clone();
    if let Some(d) = dialog(s).filter(|d| matches!(d.page, AddPage::Choose | AddPage::Storage)) {
        d.choose_storage();
        // It starts no work.
        drop(d.storage.on(opened(), &known));
        print_page(d);
        return;
    }
    s.popups_opened += 1;
    let mut d = AddDialog::new(s.popups_opened);
    d.choose_storage();
    drop(d.storage.on(opened(), &known));
    print_page(&d);
    s.popup.open_when_free(Popup::AddDrive(d));
}

/// A step of the page is done. The drives of an account that this computer came into join the list, whether the page is still open or not.
#[cfg(feature = "encryption")]
pub(crate) fn storage_done(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, serial: u64, done: StorageDone) {
    let (drives, name, accepted) = match dialog(s) {
        // An answer that is not the newest one's still counts for the picker: it knows which question it belongs to.
        Some(d) if d.storage.serial == serial || matches!(done, StorageDone::Picked { .. } | StorageDone::In(_)) => {
            let drives = d.storage.done(done);
            (drives, d.storage.drive_name().to_string(), d.storage.accepted())
        }
        Some(_) => return,
        None => match done {
            StorageDone::In(drives) => (Some(drives), crate::add_drive::DEFAULT_CLOUD_NAME.to_string(), None),
            StorageDone::Failed(why) => {
                s.error(why);
                return;
            }
            // An order that was paid is written down, and "New account" at this storage goes on with it.
            StorageDone::Picked { .. }
            | StorageDone::Paper(_)
            | StorageDone::Shown(_)
            | StorageDone::ShownAnew(_)
            | StorageDone::Pay(_) => return,
        },
    };
    if let Some(work) = dialog(s).and_then(|d| d.storage.next()) {
        storage_work(info, app, s, work);
    }
    if let Some((fingerprint, operator)) = accepted {
        if s.settings.storages.insert(fingerprint, operator.clone()).as_deref() != Some(operator.as_str()) {
            crate::save_settings(info, app, s);
        }
    }
    let Some(drives) = drives else {
        return;
    };
    let from_dialog = dialog(s).is_some();
    let entries = drives.entries(&name);
    let first = entries.first().map(|entry| entry.id.clone());
    // "Show my drives": what is in the list already keeps its name there.
    let new: Vec<DriveEntry> = entries.into_iter().filter(|entry| s.slot_index(&entry.id).is_none()).collect();
    if let (true, Some(there)) = (new.is_empty() && from_dialog, first) {
        cancel(s);
        go(info, app, s, Place::folder(&there, ""), true);
        return;
    }
    for (at, entry) in new.into_iter().enumerate() {
        let saved = save_entry(s.drives_file.as_deref(), &entry);
        // The first one closes the dialog and opens; the others join the list.
        add_slot(info, app, s, entry, None, from_dialog && at == 0, false);
        if let Err(problem) = saved {
            s.error(Phrase::new("azdrive-add-unsaved").arg("problem", problem));
        }
    }
}

/// Reads the cards of this computer for a dialog that names the storage operator of the drive `drive_id`, unless it is
/// known already ([`crate::way::goes_to`]): the dialog shows its fingerprint until they are read, its name from then on.
pub(crate) fn read_cards(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    let unread = s
        .slot_index(drive_id)
        .and_then(|index| s.slots[index].entry.operator())
        .is_some_and(|id| s.keyrings.operators().get(id).is_none());
    if unread {
        spawn(info, app, s, Job::Operators { serial: 0, work: OperatorWork::List });
    }
}

/// The page's work is done. The drives here of an operator that was added open again, and those of one that was removed
/// close: whether the page is still open or not.
pub(crate) fn operators_done(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: u64,
    done: OperatorDone,
) {
    let drives_of = |s: &DriveState, operator: &str| -> Vec<String> {
        let of = |slot: &&Slot| slot.entry.operator() == Some(operator);
        s.slots.iter().filter(of).map(|slot| slot.entry.id.clone()).collect()
    };
    match &done {
        OperatorDone::Added { id, .. } => {
            let drives = drives_of(s, id);
            for drive_id in &drives {
                // Opened anew: a newer card may name other hosts.
                if let Some(index) = s.slot_index(drive_id) {
                    crate::unlock::wipe(&mut s.slots[index]);
                }
                s.unlocks.card_is_back(drive_id);
            }
            crate::unlock::read_quietly(info, app, s, &drives);
        }
        OperatorDone::Removed { id, .. } => {
            for drive_id in drives_of(s, id) {
                // One that waited before, because the person locked it, goes on waiting when the card is back.
                let waited = s.unlocks.waits_for_user(&drive_id) && !s.unlocks.waits_for_card(&drive_id);
                crate::unlock::lock(s, &drive_id);
                if !waited {
                    s.unlocks.card_is_gone(&drive_id);
                }
            }
        }
        OperatorDone::Listed(_) | OperatorDone::Offered(..) | OperatorDone::Failed(_) => {}
    }
    if let Some(d) = dialog(s).filter(|d| d.operators.serial == serial) {
        d.operators.done(done);
    }
}

/// What a Renew dialog's checkout carries to the job: its order and the drive's vaults, where
/// the job reads the drive's price lock.
fn renew_job(s: &DriveState, d: &AddDialog) -> Option<Box<crate::jobs::RenewJob>> {
    let order = d.renew_order()?;
    let azlin = crate::periods::azlin_drives(s).get(&order.drive_id).cloned();
    Some(Box::new(crate::jobs::RenewJob {
        order,
        store: s.period_tokens.clone(),
        azlin,
    }))
}

/// Opens the form of drive `index` again (its keyring entry is gone): its settings filled in,
/// its secrets to type anew.
pub(crate) fn open_editing(s: &mut DriveState, index: usize) {
    let Some(entry) = s.slots.get(index).map(|slot| slot.entry.clone()) else {
        return;
    };
    s.popups_opened += 1;
    let d = AddDialog::editing(&entry, s.popups_opened);
    print_page(&d);
    s.popup.open(Popup::AddDrive(d));
}

/// Opens the dialog on the page that takes a join code or a claim code.
pub(crate) fn open_for_code(s: &mut DriveState) {
    open(s);
    if let Some(d) = dialog(s) {
        d.choose_claim_code();
        d.join = true;
        print_page(d);
    }
}

/// Whether this build encrypts drives. Every drive is encrypted as it is made, so a build that
/// cannot makes none.
const ENCRYPTS: bool = cfg!(feature = "encryption");

/// Why `event` does not run in a build that cannot encrypt (`encrypts` false): it would start
/// making an Azlin drive (a purchase, a test drive, a voucher's, a claimed one) that would stay
/// plain, so it stops before anything is paid or asked. `None` for every other event.
#[must_use]
pub(crate) fn refuses_making(event: &AddEvent, encrypts: bool) -> Option<String> {
    let makes = matches!(
        event,
        AddEvent::ChooseBuy
            | AddEvent::BuyAt(_)
            | AddEvent::Buy
            | AddEvent::CreateTestDrive
            | AddEvent::VoucherPage
            | AddEvent::RedeemVoucher
            | AddEvent::ClaimCodePage
            | AddEvent::PickUp
            | AddEvent::PayCash
    );
    (makes && !encrypts).then(|| t("azdrive-add-no-encryption"))
}

/// A button or a tile of the dialog.
pub(crate) fn event(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, event: AddEvent) {
    let Some(d) = dialog(s) else {
        return;
    };
    if let Some(why) = refuses_making(&event, ENCRYPTS) {
        d.error = why;
        return;
    }
    let page_before = d.page_line();
    match event {
        AddEvent::ChooseBuy => {
            // The next months of a drive are its own operator's to sell.
            if d.renew.is_none() {
                // Not while an order at another seller is being ended: its page would open here as Azlin's.
                if d.busy() && d.operator.is_some() {
                    d.error = t("azdrive-add-wait-step");
                    return;
                }
                d.error.clear();
                sell_for(s, None);
            }
            let Some(d) = dialog(s) else {
                return;
            };
            d.choose_buy();
            if d.page == AddPage::Buy {
                load_tiers(info, app, s, false);
            }
        }
        AddEvent::ChooseConnect => d.choose_connect(),
        AddEvent::Back => {
            // A payment shown is abandoned, one on its way waited for in the background.
            let _ = pay(info, app, s, Event::Close);
            if let Some(d) = dialog(s) {
                if let BuyStep::Paying { cancel, .. } = &d.step {
                    cancel.store(true, Ordering::SeqCst);
                }
                d.step = BuyStep::Idle;
                // A checkout in flight stays so: the next order asks about it first.
                if !matches!(d.pay, PayState::InFlight { .. } | PayState::Releasing { .. }) {
                    d.pay = PayState::Choosing;
                }
                d.back();
            }
        }
        AddEvent::Service(id) => {
            if !d.open_service(id) {
                d.error = t("azdrive-add-cannot-open-source");
            }
        }
        AddEvent::Tier(index) => {
            // The order is fixed while a payment runs; another tier has its own price and
            // methods, so the options are asked for again.
            if !d.busy() && d.tier != index {
                d.tier = index;
                d.notice.clear();
                load_options(info, app, s);
            }
        }
        AddEvent::Yearly => {
            if !d.busy() {
                d.yearly = !d.yearly;
                d.notice.clear();
                load_options(info, app, s);
            }
        }
        AddEvent::RetryTiers => load_tiers(info, app, s, true),
        AddEvent::RetryOptions => {
            if !d.busy() && d.options_failed().is_some() {
                load_options(info, app, s);
            }
        }
        AddEvent::WaitForTier(index) => {
            if let Some(tier) = d.closed.get(index).cloned() {
                crate::renewals::wait_for_tier(s, &tier);
            }
        }
        AddEvent::Test => test(info, app, s),
        AddEvent::SignIn => start_sign_in(info, app, s),
        AddEvent::Save => save(info, app, s),
        AddEvent::Cancel => close(info, app, s),
        AddEvent::CreateTestDrive => create_test_drive(info, app, s),
        AddEvent::Buy => buy(info, app, s),
        AddEvent::StopWaiting => {
            if d.pay.busy() {
                let _ = pay(info, app, s, Event::StopWaiting);
            } else {
                stop_waiting(info, app, s);
            }
        }
        AddEvent::Pill(method) => {
            if !d.busy() {
                d.choose_pill(method);
            }
        }
        AddEvent::PillProvider(index) => {
            if !d.busy() {
                d.choose_provider(index);
            }
        }
        AddEvent::ChangeCountry => {
            if !d.busy() {
                d.change_country();
            }
        }
        AddEvent::PickCountry(code) => {
            d.pick_country(code);
        }
        AddEvent::ConfirmCountry => confirm_country(info, app, s),
        AddEvent::Consent => {
            d.consent = !d.consent;
            if d.consent && matches!(d.pay, PayState::Choosing) {
                d.notice.clear();
            }
        }
        AddEvent::PayConfirm => {
            let name = d.card_name.clone();
            let _ = pay(info, app, s, Event::Confirm { name });
        }
        AddEvent::OpenInBrowser => {
            let _ = pay(info, app, s, Event::OpenInBrowser);
        }
        AddEvent::ClosePopover => {
            let _ = pay(info, app, s, Event::Close);
        }
        AddEvent::CheckAgain => {
            let _ = pay(info, app, s, Event::CheckAgain);
        }
        AddEvent::VoucherPage => {
            if !d.busy() {
                d.choose_voucher();
            }
        }
        AddEvent::RedeemVoucher => redeem_voucher(info, app, s),
        AddEvent::OperatorsPage => {
            d.choose_operators();
            operators(info, app, s, OperatorEvent::Open);
        }
        #[cfg(feature = "encryption")]
        AddEvent::StoragePage => d.choose_storage(),
        AddEvent::BuyAt(id) => {
            let row = d.operators.rows.iter().find(|row| row.id == id).cloned();
            let Some(row) = row.filter(|row| !d.busy() && !d.operators.busy && !row.address.is_empty()) else {
                return;
            };
            sell_for(s, Some(row.clone()));
            let Some(d) = dialog(s) else {
                return;
            };
            d.buy_at(row);
            if d.page == AddPage::Buy {
                load_tiers(info, app, s, false);
            }
        }
        AddEvent::ClaimCodePage => {
            if !d.busy() {
                d.choose_claim_code();
            }
        }
        AddEvent::PickUp => pick_up(info, app, s),
        AddEvent::PayCash => pay_cash(info, app, s),
    }
    if let Some(d) = dialog(s) {
        if d.page_line() != page_before {
            print_page(d);
        }
    }
}

/// The country picker's Continue: the picked country is the buyer's declared one - remembered on
/// this computer (the settings file) - and Buy storage shows its tiers, priced in its currency.
fn confirm_country(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(d) = dialog(s) else {
        return;
    };
    if !d.confirm_country() {
        return;
    }
    let code = d.country.clone();
    println!("AZDRIVE_COUNTRY {code}");
    if s.settings.residence_country.as_deref() != Some(code.as_str()) {
        s.settings.residence_country = Some(code);
        crate::save_settings(info, app, s);
    }
    load_tiers(info, app, s, false);
}

/// Closes the dialog; a payment waited for is waited for no more.
pub(crate) fn cancel(s: &mut DriveState) {
    if let Some(d) = dialog(s) {
        if let BuyStep::Paying { cancel, .. } = &d.step {
            cancel.store(true, Ordering::SeqCst);
        }
    }
    s.popup.close();
}

/// The user closes the dialog (Cancel, its close button, Escape): a payment shown and not
/// confirmed is abandoned (nobody may pay it later), one on its way is waited for in the
/// background (the claim stays) - then it closes.
pub(crate) fn close(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let _ = pay(info, app, s, Event::Close);
    cancel(s);
}

// ==== Connect data source ====

/// "Test connection": the form's drive opened with its secrets, ONE listing of its root.
fn test(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(d) = dialog(s) else {
        return;
    };
    if d.testing {
        return;
    }
    match d.build("test") {
        Ok(new) => {
            d.testing = true;
            d.tested = None;
            d.error.clear();
            let serial = d.serial;
            spawn(
                info,
                app,
                s,
                Job::Test {
                    serial,
                    entry: new.entry,
                    secret: new.secret,
                },
            );
        }
        Err(problem) => d.error = problem,
    }
}

/// What a sign-in's answer finds: the app and the dialog that asked.
struct SignInRef {
    app: RefAny,
    serial: u64,
}

fn print_sign_in(scheme: &str, step: &str) {
    println!("AZDRIVE_SIGN_IN {scheme} {step}");
}

/// "Sign in" of a consumer cloud's form: the provider's OAuth client from the settings (a
/// missing one is said), a fresh PKCE pair and state, the authorization request, azul's
/// sign-in session. Its answer comes back to [`on_sign_in_redirect`]; nothing is sent from
/// here but the browser's visit to the provider's page.
fn start_sign_in(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let settings = s.sign_in_settings.clone();
    let Some(d) = dialog(s) else {
        return;
    };
    let Some(provider) = d.sign_in_provider() else {
        return;
    };
    if d.signing_in() {
        return;
    }
    let plan = match sign_in::plan(provider.scheme, &settings) {
        Ok(plan) => plan,
        Err(why) => {
            d.sign_in_failed(&why);
            print_sign_in(provider.scheme, "no-client");
            return;
        }
    };
    let pkce = AuthPkce::create();
    let authorize_url = format!(
        "{}{}",
        pkce.authorize_url(
            plan.authorize_endpoint.as_str(),
            plan.client.client_id.as_str(),
            plan.scope.as_str(),
        )
        .as_str(),
        plan.extras_query()
    );
    let request = AuthRequest::create(authorize_url.as_str(), plan.redirect_uri.as_str());
    d.sign_in_waiting(PendingSignIn {
        plan,
        code_verifier: pkce.code_verifier.as_str().to_string(),
        code_challenge: pkce.code_challenge.as_str().to_string(),
        state: pkce.state.as_str().to_string(),
    });
    let serial = d.serial;
    print_sign_in(provider.scheme, "waiting");
    let _request = AuthSession::start(
        *info,
        request,
        RefAny::new(SignInRef {
            app: app.clone(),
            serial,
        }),
        on_sign_in_redirect,
    );
}

/// The sign-in session's answer (azul's `ResumeCallback`): the redirect read with the sign-in's
/// state, its code exchanged on a worker thread - or why there is none.
extern "C" fn on_sign_in_redirect(
    mut data: RefAny,
    mut info: CallbackInfo,
    result: RefAny,
) -> Update {
    let Some((mut app, serial)) = data
        .downcast_ref::<SignInRef>()
        .map(|r| (r.app.clone(), r.serial))
    else {
        return Update::DoNothing;
    };
    let Some(result) = AuthSessionResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    crate::ui_add_drive::everywhere(with_state(&mut app, &mut info, |info, app, s| {
        sign_in_returned(info, app, s, serial, &result);
    }))
}

/// What the sign-in session answered, for the dialog `serial`.
fn sign_in_returned(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: u64,
    result: &AuthSessionResult,
) {
    let Some(d) = dialog_of(s, serial) else {
        return;
    };
    let Some(pending) = d.pending_sign_in.clone() else {
        return;
    };
    let scheme = pending.plan.provider.scheme;
    let ended = match result.status {
        AuthSessionStatus::Redirected => None,
        AuthSessionStatus::Cancelled => Some(("cancelled", t("azdrive-add-sign-in-cancelled"))),
        AuthSessionStatus::TimedOut => Some(("timed-out", t("azdrive-add-sign-in-timed-out"))),
        AuthSessionStatus::Unsupported => Some((
            "unsupported",
            t_args(
                "azdrive-add-sign-in-unsupported",
                &[("why", Arg::from(result.message.as_str()))],
            ),
        )),
        AuthSessionStatus::Failed => Some((
            "failed",
            t_args(
                "azdrive-add-sign-in-unfinished",
                &[("why", Arg::from(result.message.as_str()))],
            ),
        )),
    };
    if let Some((word, why)) = ended {
        d.sign_in_failed(&why);
        print_sign_in(scheme, word);
        return;
    }
    let pkce = AuthPkce {
        code_verifier: AzString::from(pending.code_verifier.as_str()),
        code_challenge: AzString::from(pending.code_challenge.as_str()),
        state: AzString::from(pending.state.as_str()),
    };
    let code = pkce.read_redirect(result.redirect_url.clone());
    if !matches!(code.status, AuthCodeStatus::Code) {
        d.sign_in_failed(&t_args(
            "azdrive-add-sign-in-unfinished",
            &[("why", Arg::from(code.message.as_str()))],
        ));
        print_sign_in(scheme, "failed");
        return;
    }
    d.sign_in_exchanging();
    print_sign_in(scheme, "exchanging");
    spawn(
        info,
        app,
        s,
        Job::OAuthExchange {
            serial,
            plan: Box::new(pending.plan),
            code: code.code.as_str().to_string(),
            code_verifier: pending.code_verifier,
            redirect_uri: result.redirect_uri.as_str().to_string(),
        },
    );
}

/// The token endpoint's answer for the dialog `serial`: the refresh token into the form - or
/// why not.
pub(crate) fn signed_in(s: &mut DriveState, serial: u64, result: Result<Tokens, String>) {
    let Some(d) = dialog_of(s, serial) else {
        return;
    };
    let scheme = d
        .pending_sign_in
        .as_ref()
        .map_or("-", |p| p.plan.provider.scheme);
    let done = match result {
        Ok(tokens) => d.signed_in(&tokens),
        Err(why) => {
            let why = t_args(
                "azdrive-add-sign-in-token-failed",
                &[("why", Arg::from(l10n::t_label(&why)))],
            );
            d.sign_in_failed(&why);
            Err(why)
        }
    };
    println!(
        "AZDRIVE_SIGNED_IN {scheme} {}",
        if done.is_ok() { "ok" } else { "error" }
    );
}

/// A connection test's answer as the form shows it: the failure names the address it tried, and
/// an address may hold a password (pCloud's query, `user:password@`), so the red line under the
/// form shows it without (AZ-CN3).
pub(crate) fn shown(result: Result<String, String>) -> Result<String, String> {
    result.map_err(|why| azul_storage::scrub::scrub_url(&why))
}

/// A connection test's answer.
pub(crate) fn tested(s: &mut DriveState, serial: u64, result: Result<String, String>) {
    let result = shown(result);
    println!(
        "AZDRIVE_TESTED {}",
        if result.is_ok() { "ok" } else { "error" }
    );
    if let Some(d) = dialog_of(s, serial) {
        d.testing = false;
        d.tested = Some(result);
    }
}

/// "Add drive": the entry into the drives file (no secrets), the secrets into the keyring, the
/// drive in the source list - and the window goes there.
fn save(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let file_path = s.drives_file.clone();
    let Some(d) = dialog(s) else {
        return;
    };
    // What is missing first, in the form's order (building checks again).
    if let Err(problem) = d.check() {
        d.error = problem;
        return;
    }
    let id = d
        .editing
        .clone()
        .unwrap_or_else(|| config::new_drive_id(d.name.trim()));
    let new = match d.build(&id) {
        Ok(new) => new,
        Err(problem) => {
            d.error = problem;
            return;
        }
    };
    if let Err(problem) = save_entry(file_path.as_deref(), &new.entry) {
        d.error = problem;
        return;
    }
    add_slot(info, app, s, new.entry, new.secret, true, false);
}

/// Writes `entry` into the drives file at `path` (replacing the drive with its id).
fn save_entry(path: Option<&std::path::Path>, entry: &DriveEntry) -> Result<(), String> {
    let Some(path) = path else {
        return Err(t("azdrive-add-no-config-folder"));
    };
    // Under the file's lock, on the list as it is now (a second window, a drive bought while
    // another is forgotten): nobody's change is dropped.
    DrivesFile::update(path, |file| file.add(entry.clone())).map_err(|e: DriveError| {
        t_args(
            "azdrive-drive-not-saved",
            &[("detail", Arg::from(e.to_string()))],
        )
    })
}

/// A new (or re-keyed) drive joins the source list with its secret (into the keyring too,
/// unless `in_keyring`: an Azlin drive's session a worker thread stored under the drive's
/// lock); with `from_dialog` (the open dialog made it) the dialog closes and the window opens
/// the drive - a drive whose payment arrived after its dialog closed just joins the list.
pub(crate) fn add_slot(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    entry: DriveEntry,
    secret: Option<String>,
    from_dialog: bool,
    in_keyring: bool,
) {
    let id = entry.id.clone();
    let local = matches!(entry.location, azul_storage::config::DriveLocation::Local { .. });
    let moved = s
        .slot_index(&id)
        .is_some_and(|index| !crate::suspend::same_place(&s.slots[index].entry, &entry));
    let index = match s.slot_index(&id) {
        Some(index) => {
            s.slots[index] = Slot::new(entry);
            index
        }
        None => {
            s.slots.push(Slot::new(entry));
            s.slots.len() - 1
        }
    };
    s.slots[index].secret = secret.clone().map(azcloud_kit::Zeroizing::new);
    if secret.is_some() {
        // It was locked, and its keys came another way than by Unlock.
        s.unlocks.unlocked(&id);
    }
    if moved {
        // A paused transfer was planned for the place this id named before.
        crate::suspend::drive_gone(info, app, s, &id);
    }
    if from_dialog {
        cancel(s);
        s.selected_drive = Some(index);
    }
    if local {
        s.tree.locations_open = true;
        refresh_disks(s);
    } else {
        s.tree.cloud_open = true;
    }
    println!("AZDRIVE_ADDED {id}");
    let name = s.slots[index].entry.name.clone();
    let stored_already = in_keyring && secret.is_some();
    match secret {
        Some(secret) if !in_keyring => keyring(
            info,
            app,
            s,
            KeyringOp::Store {
                drive_id: id.clone(),
            },
            KeyringCall::Store(config::keyring_key(&id), secret),
        ),
        Some(_) => {}
        None => s.success(Phrase::new("azdrive-is-a-drive").arg("name", name.as_str())),
    }
    if from_dialog {
        go(info, app, s, Place::folder(&id, ""), true);
        if stored_already {
            s.success(Phrase::new("azdrive-add-drive-with-session").arg("name", name.as_str()));
        }
    } else {
        s.info(Phrase::new("azdrive-add-drive-ready").arg("name", name.as_str()));
    }
}

// ==== Buy storage ====

/// Asks the token server for its tiers (once; `again` after a failure).
fn load_tiers(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, again: bool) {
    let run = s.token.url.clone();
    let Some(d) = dialog(s) else {
        return;
    };
    let token_url = d.place(run.as_deref());
    let wanted = match &d.tiers {
        TiersState::NotLoaded => true,
        TiersState::Failed(_) => again,
        // Refused for this buyer's country: only another country asks again.
        TiersState::Loading | TiersState::Loaded(_) | TiersState::Refused(_) => false,
    };
    if !wanted {
        return;
    }
    let Some(token_url) = token_url else {
        d.tiers = TiersState::Failed(no_token_server());
        return;
    };
    d.tiers = TiersState::Loading;
    let serial = d.serial;
    let country = d.country.clone();
    spawn(
        info,
        app,
        s,
        Job::Tiers {
            serial,
            token_url,
            country,
        },
    );
}

/// Why Buy storage cannot ask anyone.
fn no_token_server() -> String {
    t("azdrive-add-no-token-server")
}

/// The tier list's answer; then the payment options are asked for (the page is ready -
/// `AZDRIVE_TIERS` - once they have answered too).
pub(crate) fn tiers_answered(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: u64,
    country: &str,
    result: Result<Tiers, TiersFailed>,
    closed: Vec<String>,
) {
    // A list for the country declared before is not this one's (its prices are in another
    // currency): the list asked for since answers.
    let Some(d) = dialog_of(s, serial).filter(|d| d.tiers_current(country)) else {
        return;
    };
    match result {
        Ok(tiers) => {
            d.tiers_loaded(tiers);
            // "Tell me when it is back" watches Azlin's list.
            d.closed = if d.operator.is_none() { closed } else { Vec::new() };
            load_options(info, app, s);
        }
        Err(TiersFailed::Refused(said)) => {
            println!("AZDRIVE_TIERS_REFUSED");
            d.tiers = TiersState::Refused(l10n::t_text(&said));
        }
        Err(TiersFailed::Failed(why)) => d.tiers = TiersState::Failed(why),
    }
}

/// Asks the token server for its payment options for the chosen tier and period and the
/// payer's country (`GET /v1/checkout/options`).
fn load_options(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let run = s.token.url.clone();
    let Some(d) = dialog(s) else {
        return;
    };
    let token_url = d.place(run.as_deref());
    let Some(token_url) = token_url else {
        d.offer = OfferState::Failed(no_token_server());
        tiers_ready(d);
        return;
    };
    // No tier chosen: there is nothing to ask the options of (and no currency to guess).
    let Some((tier, currency)) = d
        .chosen_tier()
        .map(|t| (t.id.clone(), t.currency.as_str().to_string()))
    else {
        d.offer = OfferState::NotLoaded;
        tiers_ready(d);
        return;
    };
    d.offer = OfferState::Loading;
    let job = Job::Options {
        serial: d.serial,
        asked: d.options_key(),
        token_url,
        tier,
        months: d.months(),
        country: d.country.clone(),
        currency,
    };
    spawn(info, app, s, job);
}

/// The payment options' answer: the offer, narrowed by azlin-pay's registry (what it dropped
/// goes to the log), the token server's refusal of this buyer (its own sentence, shown as it
/// is: a country it does not serve), or the v1 checkout (an older token server, a failure).
pub(crate) fn options_answered(
    s: &mut DriveState,
    serial: u64,
    asked: &str,
    result: Result<Option<String>, OptionsFailed>,
) {
    let run = s.token.url.clone();
    // An answer for the order as it was before (another tier, period or country) is dropped:
    // the one asked for since answers.
    let Some(d) = dialog_of(s, serial).filter(|d| d.options_current(asked)) else {
        return;
    };
    match offer_from(d.address(run.as_deref()), result) {
        OptionsAnswer::Offer(offer) => d.offer_loaded(offer),
        OptionsAnswer::State(state) => d.offer = state,
    }
    tiers_ready(d);
}

/// What an options call came to.
pub(crate) enum OptionsAnswer {
    /// The offer, narrowed by azlin-pay's registry.
    Offer(Offer),
    /// No offer: the state the dialog's offer is in.
    State(OfferState),
}

/// What the options call's answer `result` from the token server at `token_url` makes of the
/// dialog's offer: the offer narrowed by azlin-pay's registry (what it dropped goes to the log),
/// the token server's refusal of this buyer (its own sentence, shown as it is: a country it does
/// not serve), the v1 checkout (an older token server ON THIS COMPUTER that has no such route),
/// or a failure to ask again. A production token server whose route is missing is a failure, not
/// a page to fall back to (X-AR5b-19).
pub(crate) fn offer_from(
    token_url: &str,
    result: Result<Option<String>, OptionsFailed>,
) -> OptionsAnswer {
    match result {
        Ok(Some(text)) => match Offer::parse(&text, &OfferContext::for_token_url(token_url)) {
            Ok(offer) => {
                for why in &offer.dropped {
                    eprintln!("[azdrive] a payment option was not taken: {why}");
                }
                OptionsAnswer::Offer(offer)
            }
            Err(why) => OptionsAnswer::State(OfferState::Failed(why.to_string())),
        },
        Ok(None) if crate::add_drive::v1_page_allowed(token_url) => {
            OptionsAnswer::State(OfferState::Legacy)
        }
        Ok(None) => OptionsAnswer::State(OfferState::Failed(t("azdrive-add-options-missing"))),
        Err(OptionsFailed::Refused(said)) => {
            println!("AZDRIVE_PAY_REFUSED");
            OptionsAnswer::State(OfferState::Refused(l10n::t_text(&said)))
        }
        Err(OptionsFailed::Failed(why)) => OptionsAnswer::State(OfferState::Failed(why)),
    }
}

/// The page is ready: the tiers and the payment options are in.
fn tiers_ready(d: &AddDialog) {
    if let TiersState::Loaded(tiers) = &d.tiers {
        println!("AZDRIVE_TIERS {}", tiers.tiers.len());
    }
    print_pills(d);
}

/// For scripts: the pills shown now (`-`: none, the v1 checkout).
fn print_pills(d: &AddDialog) {
    let line = d.pills_line();
    println!(
        "AZDRIVE_PILLS {}",
        if line.is_empty() { "-" } else { line.as_str() }
    );
}

/// The chosen tier's id, the bought drive's name and the token server - or why Buy storage
/// cannot go on (said in the dialog).
fn buy_parts(s: &mut DriveState) -> Option<(String, String, String, u64)> {
    let run = s.token.url.clone();
    let d = dialog(s)?;
    let token_url = d.place(run.as_deref());
    if d.busy() {
        return None;
    }
    // The token server refused this buyer (a country it does not serve): its refusal stands.
    if let Some(sentence) = d.refused().map(String::from) {
        d.notice = sentence;
        return None;
    }
    let Some(token_url) = token_url else {
        d.notice = no_token_server();
        return None;
    };
    let Some(tier) = d.chosen_tier().map(|t| t.id.clone()) else {
        d.notice = t("azdrive-add-choose-tier");
        return None;
    };
    if d.buy_name.trim().is_empty() {
        d.notice = t("azdrive-add-give-name");
        return None;
    }
    Some((tier, d.buy_name.trim().to_string(), token_url, d.serial))
}

/// "Create test drive": a drive without payment (a development token server).
/// "Redeem voucher"'s Redeem: the voucher's new drive (its tier, else the one chosen), its
/// session into the keyring like a test drive's; the answer is a bought drive's.
fn redeem_voucher(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let run = s.token.url.clone();
    let keyring = s.keyrings.user().clone();
    let Some(d) = dialog(s) else {
        return;
    };
    let token_url = d.place(run.as_deref());
    if d.busy() {
        return;
    }
    let Some(token_url) = token_url else {
        d.notice = no_token_server();
        return;
    };
    let code = d.voucher_code.trim().to_string();
    if code.is_empty() {
        d.notice = t("azdrive-voucher-type-code");
        return;
    }
    let tier = d.chosen_tier().map(|t| t.id.clone()).unwrap_or_default();
    let serial = d.serial;
    d.step = BuyStep::Creating;
    d.notice = t("azdrive-voucher-redeeming");
    spawn(
        info,
        app,
        s,
        Job::RedeemVoucher {
            serial,
            token_url,
            code,
            tier,
            drive: None,
            keyring,
        },
    );
}

fn create_test_drive(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some((tier, name, token_url, serial)) = buy_parts(s) else {
        return;
    };
    if let Some(d) = dialog(s) {
        d.step = BuyStep::Creating;
        d.notice = t("azdrive-add-creating-test-drive");
    }
    let keyring = s.keyrings.user().clone();
    spawn(
        info,
        app,
        s,
        Job::CreateTestDrive {
            serial,
            token_url,
            name,
            tier,
            keyring,
        },
    );
}

/// "Buy": with the token server's payment options, the chosen pill's checkout through azlin-pay's
/// machine (the consent first); without them the v1 checkout, its payment page in the browser.
fn buy(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if dialog(s).is_some_and(|d| d.refused().is_some()) {
        let _ = buy_parts(s);
        return;
    }
    // The payment options failed: the buyer asks again; a weaker page is not taken instead.
    if let Some(d) = dialog(s) {
        if let Some(why) = d.options_failed().map(String::from) {
            d.notice = t_args(
                "azdrive-add-options-failed",
                &[("why", Arg::from(l10n::t_label(&why)))],
            );
            return;
        }
    }
    if !dialog(s).is_some_and(|d| d.pays_with_pills()) {
        buy_on_the_payment_page(info, app, s);
        return;
    }
    if buy_parts(s).is_none() {
        return;
    }
    let look = look_name(info);
    let Some(d) = dialog(s) else {
        return;
    };
    d.look_name = look;
    let Some(choice) = d.choice() else {
        d.notice = t("azdrive-add-choose-payment");
        return;
    };
    let consent = d.consent;
    d.cash_order = false;
    // What the payer typed for a method that asks the app; the machine checks it and the
    // checkout takes it (the dialog drops it then).
    let payer = d.payer.clone();
    let _ = pay(
        info,
        app,
        s,
        Event::Pay {
            choice,
            consent,
            payer,
        },
    );
}

/// "Pay with cash by post": the cash checkout through azlin-pay's machine, made of the registry's
/// cash provider (the token server says it takes cash in its tier list). Without payment options
/// the order is the button itself, as Buy on the v1 page is; with them the box is ticked first.
fn pay_cash(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if buy_parts(s).is_none() {
        return;
    }
    let Some(d) = dialog(s) else {
        return;
    };
    let Some(choice) = d.cash_choice() else {
        d.notice = t("azdrive-add-no-cash");
        return;
    };
    if d.offer().is_none() {
        // No payment options: the consent is the page's note, the button the order (the
        // checkout says so to the token server).
        d.consent = true;
    }
    let consent = d.consent;
    d.cash_order = true;
    // Cash by post asks nothing about the payer.
    let payer = azul_pay::Payer::default();
    let _ = pay(
        info,
        app,
        s,
        Event::Pay {
            choice,
            consent,
            payer,
        },
    );
}

/// The look the provider's fields should take: the app theme and the mode (`flora-dark`).
fn look_name(info: &CallbackInfo) -> String {
    let theme: String = info
        .get_theme()
        .as_str()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    let mode = match info.get_mode().into_option() {
        Some(DarkLightMode::Dark) => "dark",
        _ => "light",
    };
    let theme = if theme.is_empty() { "flat" } else { theme.as_str() };
    format!("{theme}-{mode}")
}

/// Whether the order button must first end the checkout the dialog has in flight: it may be paid
/// already or any moment, so a new order waits for its end ([`Event::Release`]) - the same for
/// the pills' order and the v1 page's (AZ-P4). Nothing in flight, a checkout that runs (the
/// machine is busy: it ends itself) and a declined one do not.
pub(crate) fn must_release_first(d: &AddDialog) -> bool {
    !d.pay.may_order() && !d.pay.busy()
}

/// The v1 checkout: on the keyring's list of unfinished checkouts with its claim key; its
/// payment page opens in the browser when it is made.
fn buy_on_the_payment_page(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    // A checkout in flight may be paid already or any moment: the machine ends it first, as for
    // an order of its own, and this order goes on from the button when it is ended (AZ-P4).
    if dialog_ref(s).is_some_and(must_release_first) {
        let _ = pay(info, app, s, Event::Release);
        return;
    }
    let Some((tier, name, token_url, serial)) = buy_parts(s) else {
        return;
    };
    let (months, method) = match dialog(s) {
        Some(d) => {
            d.step = BuyStep::StartingCheckout;
            d.notice = t("azdrive-add-preparing-payment");
            let method = d.chosen_tier().map_or(azcloud_kit::token::DEFAULT_METHOD, |tier| {
                tier.v1_method()
            });
            (d.months(), method.to_string())
        }
        None => return,
    };
    let keyring = s.keyrings.user().clone();
    let renew = dialog_ref(s).and_then(|d| renew_job(s, d));
    let quote = dialog_ref(s).and_then(|d| d.quote_for(None));
    if let Some(d) = dialog(s) {
        d.charge = None;
    }
    spawn(
        info,
        app,
        s,
        Job::Checkout {
            serial,
            token_url,
            tier,
            months,
            method,
            name,
            keyring,
            via: None,
            renew,
            quote,
        },
    );
}

// ==== The checkout machine (azlin-pay) ====

/// Feeds `event` to the dialog's checkout machine and runs its effects; whether the web view's
/// navigation `event` asked about is to be cancelled (`prevent_default` - also when no dialog
/// is there to ask).
pub(crate) fn pay(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    event: Event,
) -> bool {
    let navigation = matches!(event, Event::Navigation { .. });
    let Some(d) = dialog(s) else {
        return navigation;
    };
    let before = d.pay.name();
    let state = std::mem::replace(&mut d.pay, PayState::Choosing);
    let (next, effects) = azul_pay::step(state, event);
    if next.name() != before {
        println!("AZDRIVE_PAY {}", next.name());
    }
    // The dialog's checkout went in flight: the next opening of the dialog starts there too.
    let went_in_flight = match (&next, &d.kept) {
        (PayState::InFlight { checkout_id }, Some(kept)) if kept.checkout_id == *checkout_id => {
            Some(kept.clone())
        }
        _ => None,
    };
    d.pay = next;
    if let Some(kept) = went_in_flight {
        if !s.in_flight.iter().any(|c| c.checkout_id == kept.checkout_id) {
            s.in_flight.push(kept);
        }
    }
    let mut cancel = false;
    for effect in effects {
        cancel |= run_effect(info, app, s, effect);
    }
    cancel
}

/// One effect of the machine; whether it cancels the navigation asked about.
fn run_effect(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, effect: Effect) -> bool {
    match effect {
        Effect::CreateCheckout { surface, payer, .. } => {
            start_pay_checkout(info, app, s, surface, payer);
        }
        Effect::ShowSurface(surface) => {
            println!(
                "AZDRIVE_PAY_SURFACE {} {}",
                surface.kind.as_str(),
                surface.url.host()
            );
            if let Some(d) = dialog(s) {
                d.notice.clear();
            }
        }
        Effect::WebviewNavigate(url) => {
            let node = info
                .get_node_id_by_marker(AzString::from(ids::PAY_WEBVIEW_MARKER))
                .into_option();
            match node {
                Some(node) => info.webview_navigate(node, AzString::from(url.reveal())),
                None => {
                    if let Some(d) = dialog(s) {
                        d.notice = t("azdrive-add-pay-page-not-shown");
                    }
                }
            }
        }
        Effect::AllowNavigation => {}
        Effect::CancelNavigation => return true,
        Effect::OpenBrowser(url) => open_browser(s, &url),
        Effect::SwitchSurface { checkout_id, kind } => {
            let token_url = s.token.url.clone().unwrap_or_default();
            let Some(d) = dialog(s) else {
                return false;
            };
            let Some((checkout, _)) = d.pay.presenting() else {
                return false;
            };
            let job = Job::Surface {
                serial: d.serial,
                token_url: checkout_token_url(d, &token_url),
                checkout_id,
                kind,
                choice: Box::new(checkout.choice.clone()),
                look: d.look(),
            };
            spawn(info, app, s, job);
        }
        Effect::Abandon { checkout_id } => {
            let token_url = s.token.url.clone().unwrap_or_default();
            let keyring = s.keyrings.user().clone();
            let token_url = match dialog(s) {
                Some(d) => checkout_token_url(d, &token_url),
                None => token_url,
            };
            spawn(
                info,
                app,
                s,
                Job::Abandon {
                    token_url,
                    checkout_id,
                    keyring,
                },
            );
        }
        // The checkout in flight ended: the order asked for meanwhile goes on, from the button
        // it was asked with (the dialog still holds what it needs).
        Effect::OrderAgain => {
            if dialog(s).is_some_and(|d| d.cash_order) {
                pay_cash(info, app, s);
            } else {
                buy(info, app, s);
            }
        }
        Effect::StartPoll { checkout_id } => start_poll(info, app, s, &checkout_id),
        Effect::StopPoll => {
            if let Some(d) = dialog(s) {
                if let BuyStep::Paying { cancel, .. } = &d.step {
                    cancel.store(true, Ordering::SeqCst);
                }
                d.step = BuyStep::Idle;
            }
            start_claims(info, app, s);
        }
        Effect::Notice(notice) => {
            if let Notice::Blocked { host } = &notice {
                println!("AZDRIVE_PAY_BLOCKED {host}");
            }
            if let Some(d) = dialog(s) {
                d.notice = crate::pay_words::notice(&notice);
            }
        }
        // Cash by post: the two pages are offered (the dialog shows them), the order joins the
        // drive list.
        Effect::ShowPaper(slip) => crate::cash::posted(s, &slip),
    }
    false
}

/// The token server the dialog's checkout was made at (the keyring's entry knows), else this
/// run's.
fn checkout_token_url(d: &AddDialog, fallback: &str) -> String {
    match &d.kept {
        Some(kept) if !kept.token_url.is_empty() => kept.token_url.clone(),
        _ => fallback.to_string(),
    }
}

/// The machine's checkout through the chosen provider: on the keyring's list with its claim key
/// before anything shows it.
fn start_pay_checkout(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    surface: azul_pay::SurfaceKind,
    payer: Option<azul_pay::Payer>,
) {
    let run = s.token.url.clone();
    let keyring = s.keyrings.user().clone();
    let renew = dialog_ref(s).and_then(|d| renew_job(s, d));
    let Some(d) = dialog(s) else {
        return;
    };
    let token_url = d.place(run.as_deref());
    // The payer's details leave with this checkout alone: the dialog keeps none of them.
    let _ = d.take_payer();
    let PayState::Preparing { choice, .. } = &d.pay else {
        return;
    };
    // What the buyer was shown for the chosen method: the checkout is held to it.
    let quote = d.quote_for(Some(choice));
    d.charge = None;
    let PayState::Preparing { choice, .. } = &d.pay else {
        return;
    };
    let via = PayVia {
        choice: choice.clone(),
        surface,
        look: d.look(),
        country: d.country.clone(),
        business: d.business().ok().flatten(),
        consent: d.consent,
        payer,
    };
    let (Some(token_url), Some(tier)) = (token_url, d.chosen_tier().map(|t| t.id.clone())) else {
        let _ = pay(
            info,
            app,
            s,
            Event::CreateFailed(t("azdrive-add-no-server-or-tier")),
        );
        return;
    };
    d.step = BuyStep::StartingCheckout;
    d.notice = t("azdrive-add-preparing-payment");
    d.kept = None;
    let job = Job::Checkout {
        serial: d.serial,
        token_url,
        tier,
        months: d.months(),
        // Through a provider the checkout names its method itself.
        method: String::new(),
        name: d.buy_name.trim().to_string(),
        keyring,
        via: Some(Box::new(via)),
        renew,
        quote,
    };
    spawn(info, app, s, job);
}

/// The system browser opens `url` (a headless run opens nothing); the dialog says where, the
/// script line names the host only.
fn open_browser(s: &mut DriveState, url: &SecretUrl) {
    println!("AZDRIVE_OPEN_BROWSER {}", url.host());
    let page = url.reveal();
    let opened = azul_appkit::files::open_link(page.as_str()).is_ok();
    if !opened {
        if let Some(d) = dialog(s) {
            d.notice = t_args(
                "azdrive-add-open-pay-page",
                &[("page", Arg::from(page.to_string()))],
            );
        }
    }
}

/// The dialog waits for the drive of the machine's checkout (the claim flow's wait).
fn start_poll(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, checkout_id: &str) {
    let keyring = s.keyrings.user().clone();
    let Some(d) = dialog(s) else {
        return;
    };
    let Some(kept) = d.kept.clone().filter(|k| k.checkout_id == checkout_id) else {
        return;
    };
    if let BuyStep::Paying { cancel, .. } = &d.step {
        cancel.store(true, Ordering::SeqCst);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    d.step = BuyStep::Paying {
        checkout_id: checkout_id.to_string(),
        cancel: cancel.clone(),
    };
    let serial = d.serial;
    let token_url = kept.token_url.clone();
    spawn(
        info,
        app,
        s,
        Job::AwaitPayment {
            serial,
            checkout: kept,
            token_url,
            keyring,
            cancel,
        },
    );
}

/// The next surface of the machine's checkout (or why there is none).
pub(crate) fn surface_answered(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: u64,
    result: Result<azul_pay::Surface, Text>,
) {
    if dialog_of(s, serial).is_none() {
        return;
    }
    let event = match result {
        Ok(surface) => Event::Switched(surface),
        Err(why) => Event::SwitchFailed(l10n::t_text(&why)),
    };
    let _ = pay(info, app, s, event);
}

/// What an abandon found: an ended checkout is off the keyring's list; one paid meanwhile, or
/// one the token server could not end, stays on it in flight - the background claims bring its
/// drive, and a new order asks about it first. The dialog's machine hears the answer.
pub(crate) fn abandoned(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    checkout_id: &str,
    result: Abandoned,
) {
    let outcome = match &result {
        Abandoned::Ended | Abandoned::Settled => {
            println!("AZDRIVE_ABANDONED {checkout_id} ok");
            s.in_flight.retain(|c| c.checkout_id != checkout_id);
            AbandonOutcome::Ended
        }
        // Over for the buyer, who may order again; the entry and its claim secret stay on the
        // list for the day the token server puts the payment back, and the claims ask once a day
        // (X-DELTA-MONEY5-1).
        Abandoned::TakenBack => {
            eprintln!(
                "[azdrive] the payment of the checkout {checkout_id} was taken back: it stays on \
                 the list"
            );
            s.in_flight.retain(|c| c.checkout_id != checkout_id);
            start_claims(info, app, s);
            AbandonOutcome::Ended
        }
        Abandoned::Kept { paid, why } => {
            println!(
                "AZDRIVE_ABANDONED {checkout_id} {}",
                if *paid { "paid" } else { "kept" }
            );
            eprintln!("[azdrive] the checkout {checkout_id} stays on the list: {why}");
            // The dialog's own checkout is known here; any other the claims report.
            let kept = dialog(s)
                .and_then(|d| d.kept.clone())
                .filter(|k| k.checkout_id == checkout_id);
            if let Some(kept) = kept {
                if !s.in_flight.iter().any(|c| c.checkout_id == checkout_id) {
                    s.in_flight.push(kept);
                }
            }
            start_claims(info, app, s);
            if *paid {
                AbandonOutcome::Paid
            } else {
                AbandonOutcome::Open
            }
        }
    };
    let _ = pay(
        info,
        app,
        s,
        Event::Abandoned {
            checkout_id: checkout_id.to_string(),
            outcome,
        },
    );
}

/// The background claims found `checkout`, whose payment may be under way (bought here, not
/// claimed yet): a new order asks about it first.
pub(crate) fn in_flight(s: &mut DriveState, checkout: PendingCheckout) {
    if !s.in_flight.iter().any(|c| c.checkout_id == checkout.checkout_id) {
        s.in_flight.push(checkout.clone());
    }
    if let Some(d) = dialog(s) {
        if matches!(d.pay, PayState::Choosing) && d.sold(&checkout) {
            d.pay = PayState::InFlight {
                checkout_id: checkout.checkout_id.clone(),
            };
            d.kept = Some(checkout);
        }
    }
}

/// The checkout's answer. Through a provider: the machine shows its surface (the checkout is on
/// the keyring's list already). The v1 checkout: its payment page opens in the browser, and the
/// dialog waits for the drive (a payment the dialog does not see still brings the drive).
pub(crate) fn checkout_started(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: u64,
    result: Result<Started, StartFailed>,
) {
    let (result, prices_moved, renewal) = match result {
        Ok(started) => (Ok(started), false, None),
        Err(failed) => (Err(failed.why), failed.prices_moved, failed.renewal),
    };
    checkout_made(info, app, s, serial, result);
    if let (Some(price), Some(d)) = (renewal, dialog_of(s, serial)) {
        d.renewal_costs(price);
    }
    // The token server charges something else than the page said: the prices on it are stale.
    if prices_moved {
        if let Some(d) = dialog_of(s, serial) {
            d.tiers = TiersState::NotLoaded;
            d.offer = OfferState::NotLoaded;
            load_tiers(info, app, s, false);
        }
    }
}

/// [`checkout_started`] for the answer in words.
fn checkout_made(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: u64,
    result: Result<Started, Text>,
) {
    let keyring = s.keyrings.user().clone();
    if dialog_of(s, serial).is_none() {
        match result {
            // A checkout through a provider whose popover nobody sees: nobody pays it.
            Ok(started) if started.created.is_some() => {
                let job = Job::Abandon {
                    token_url: started.kept.token_url.clone(),
                    checkout_id: started.checkout.checkout_id.clone(),
                    keyring,
                };
                spawn(info, app, s, job);
            }
            // The dialog closed while the v1 checkout was made: the background claims wait
            // for it.
            Ok(_) => start_claims(info, app, s),
            Err(_) => {}
        }
        return;
    }
    let Some(d) = dialog_of(s, serial) else {
        return;
    };
    // Through a provider: the machine decides (a checkout for a popover that closed meanwhile
    // is abandoned by it).
    let through_provider = matches!(&result, Ok(started) if started.created.is_some())
        || matches!(d.pay, PayState::Preparing { .. });
    if through_provider {
        d.step = BuyStep::Idle;
        let event = match result {
            Ok(started) => {
                println!("AZDRIVE_CHECKOUT {}", started.checkout.checkout_id);
                d.charge = Some(started.checkout.charge.cents().clone());
                d.kept = Some(started.kept);
                match (started.created, started.cash) {
                    (Some(created), _) => Event::Created(Box::new(created)),
                    (None, Some(slip)) => Event::Posted(Box::new(slip)),
                    (None, None) => Event::CreateFailed(t("azdrive-add-no-surface")),
                }
            }
            Err(why) => Event::CreateFailed(l10n::t_text(&why)),
        };
        let _ = pay(info, app, s, event);
        return;
    }
    let (checkout, kept) = match result {
        Ok(started) => (started.checkout, started.kept),
        Err(why) => {
            d.step = BuyStep::Idle;
            d.notice = t_args(
                "azdrive-add-pay-not-prepared",
                &[("why", Arg::from(l10n::t_text(&why)))],
            );
            return;
        }
    };
    let token_url = kept.token_url.clone();
    println!("AZDRIVE_CHECKOUT {}", checkout.checkout_id);
    d.charge = Some(checkout.charge.cents().clone());
    // The page this token server builds for the checkout (the answer's was checked to be it,
    // and nothing it names is opened): an address of the app's own making.
    let address = match kept.operator() {
        None => token_url.clone(),
        // The operator the dialog sells for; it changed only when this order was given up.
        Some(id) => d.operator.as_ref().filter(|row| row.id == id).map(|row| row.address.clone()).unwrap_or_default(),
    };
    let page = azcloud_kit::pay_page(&address, &checkout.checkout_id).unwrap_or_default();
    let opened = azul_appkit::files::open_link(page.as_str()).is_ok();
    let cancel = Arc::new(AtomicBool::new(false));
    d.step = BuyStep::Paying {
        checkout_id: checkout.checkout_id.clone(),
        cancel: cancel.clone(),
    };
    d.notice = if opened {
        t("azdrive-add-pay-page-open")
    } else {
        t_args(
            "azdrive-add-pay-page-open-yourself",
            &[("page", Arg::from(page.clone()))],
        )
    };
    spawn(
        info,
        app,
        s,
        Job::AwaitPayment {
            serial,
            checkout: kept,
            token_url,
            keyring,
            cancel,
        },
    );
}

/// "Stop waiting": the payment page stays where it is; the dialog asks no more, the background
/// claims do (and every start of AzDrive): a payment made now still brings the drive.
fn stop_waiting(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(d) = dialog(s) else {
        return;
    };
    let stopped = match &d.step {
        BuyStep::Paying {
            cancel,
            checkout_id,
        } => {
            cancel.store(true, Ordering::SeqCst);
            Some(t_args(
                "azdrive-add-stopped-waiting-for",
                &[("checkout", Arg::from(checkout_id.as_str()))],
            ))
        }
        _ => None,
    };
    d.step = BuyStep::Idle;
    d.notice = stopped
        .clone()
        .unwrap_or_else(|| t("azdrive-add-stopped-waiting"));
    if stopped.is_some() {
        start_claims(info, app, s);
    }
}

/// The wait for a payment ended without a drive: why - said in the dialog, else in the window
/// (the checkout's end is said once). Empty: the dialog stopped waiting ("Stop waiting", Back,
/// Cancel, the dialog closed), and the background claims wait for the payment instead.
pub(crate) fn payment_ended(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: u64,
    why: Text,
    ended: bool,
) {
    if why.is_empty() {
        start_claims(info, app, s);
        return;
    }
    let said = l10n::t_text(&why);
    let waiting = match dialog_of(s, serial) {
        Some(d) => {
            d.step = BuyStep::Idle;
            matches!(d.pay, PayState::Waiting { .. })
        }
        None => {
            s.info(why);
            if ended {
                start_claims(info, app, s);
            }
            return;
        }
    };
    if waiting {
        // The machine's checkout ended: a new order may follow. One that did not end (the wait
        // timed out) stays in flight: a new order asks about it first.
        let event = if ended {
            Event::Declined(said.clone())
        } else {
            Event::StopWaiting
        };
        let _ = pay(info, app, s, event);
    }
    if let Some(d) = dialog_of(s, serial) {
        d.notice = said;
    }
    // A checkout that ended - or stays on the list taken back - leaves the claims to look at what
    // is left, and to say when to come back for it.
    if ended {
        start_claims(info, app, s);
    }
}

/// A development server's test drive: into the drives file under the name typed, into the
/// source list with its session (the keyring has it: the job wrote it under the drive's lock -
/// unless the keyring did not take it, then it is tried once more from here).
pub(crate) fn bought(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: u64,
    result: Result<BoughtDrive, Text>,
) {
    let token_url = s.token.url.clone().unwrap_or_default();
    let file_path = s.drives_file.clone();
    let (name, open) = match dialog_of(s, serial) {
        Some(d) => (d.buy_name.trim().to_string(), true),
        None => (String::new(), false),
    };
    let bought = match result {
        Ok(bought) => bought,
        Err(why) => {
            if let Some(d) = dialog_of(s, serial) {
                d.step = BuyStep::Idle;
                d.notice = l10n::t_text(&why);
            } else {
                s.error(Phrase::new("azdrive-add-not-made").arg("why", l10n::t_text(&why)));
            }
            return;
        }
    };
    let entry = bought.bundle.entry_named(&name, &token_url);
    let saved = save_entry(file_path.as_deref(), &entry);
    let in_keyring = bought.unsaved.is_none();
    // The session is kept even when the drives file cannot take the entry: the drive token is
    // the only way back into the drive.
    let drive_id = entry.id.clone();
    add_slot(info, app, s, entry, Some(bought.session), open, in_keyring);
    if let Err(problem) = saved {
        // Said in the window (the dialog closed with the drive).
        s.error(Phrase::new("azdrive-add-unsaved").arg("problem", problem));
    }
    // "We always encrypt": the new drive's keys and recovery sheet are part of its making.
    #[cfg(feature = "encryption")]
    crate::encryption::encrypt_new_drive(info, app, s, &drive_id);
    #[cfg(not(feature = "encryption"))]
    let _ = drive_id;
}

// ==== The claims: a paid drive reaches AzDrive however late ====

/// Starts the background claims of the keyring's unfinished checkouts, unless they run: when the
/// person enters the Add drive flow ([`crate::lifecycle`]), after a purchase and after "Stop
/// waiting". It is the person's action: it opens the keyring's gate. The list of the checkouts
/// is in the keyring, so looking at it needs the keyring, and nobody asked for it before.
pub(crate) fn start_claims(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    s.open_keyring("claim checkouts");
    run_claims(info, app, s);
}

/// The window's timer starts the next run of the claims, if the keyring was opened already. It
/// never opens it.
pub(crate) fn run_claims_in_background(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.keyrings.gate().is_open() {
        run_claims(info, app, s);
    }
}

fn run_claims(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    // One run at a time; this run decides when the next is due ([`ClaimsClock::start`]).
    if !s.claims.start() {
        return;
    }
    // The cash orders are asked in this run: their next daily look is a day from now.
    crate::cash::looked(s);
    // Background work: an entry only a prompt would hand over waits for the next run.
    let keyring = s.keyrings.background().clone();
    let token_url = s.token.url.clone();
    let store = crate::periods::store_through(&s.period_tokens, &keyring);
    let cash_every = s.cash_looks.every();
    spawn(
        info,
        app,
        s,
        Job::Claims {
            keyring,
            token_url,
            store,
            drives: crate::periods::azlin_drives(s),
            cash_every,
        },
    );
}

/// A paid checkout's drive, its session in the keyring (written there under the drive's lock):
/// from the dialog's wait (`serial`: the dialog closes and the window opens the drive) or from
/// the background claims (it joins the source list, the window stays where it is). Idempotent
/// by drive id: a drive the window has keeps its slot and its session. Once the drive is in the
/// drives file its checkout is finished (AZDRIVE-INTEGRATION §4): it leaves the keyring's list,
/// a paid one only after its period tokens are issued and kept ([`Job::FinishCheckout`]); until
/// then the next start claims it again.
pub(crate) fn claimed(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: Option<u64>,
    checkout: &PendingCheckout,
    claimed: &Claimed,
) {
    let drive_id = claimed.bundle.drive_id().to_string();
    println!("AZDRIVE_CLAIMED {} {drive_id}", checkout.checkout_id);
    receipt_not_kept(s, &checkout.checkout_id, &claimed.record);
    // The first look at the drive (its status, a redemption) waits a random while: from the
    // buyer's address in this very second it would tie the payer to the drive (ENT27 n50).
    crate::periods::look_after_claim(s, &drive_id);
    s.in_flight.retain(|c| c.checkout_id != checkout.checkout_id);
    crate::cash::claimed(s, &checkout.checkout_id);
    // A checkout picked up by its claim code learns its tier from the sealed sign-up: its
    // period tokens are issued for it.
    let mut checkout = checkout.clone();
    if checkout.tier.is_empty() {
        checkout.tier = claimed.bundle.tier.clone().unwrap_or_default();
    }
    let checkout = &checkout;
    let token_url = if checkout.token_url.is_empty() {
        s.token.url.clone().unwrap_or_default()
    } else {
        checkout.token_url.clone()
    };
    let from_dialog = serial.is_some_and(|serial| dialog_of(s, serial).is_some());
    let in_drives_file = match s.slot_index(&drive_id) {
        Some(index) => {
            if from_dialog {
                cancel(s);
                s.selected_drive = Some(index);
                go(info, app, s, Place::folder(&drive_id, ""), true);
            }
            true
        }
        None => {
            let entry = claimed.bundle.entry_named(&checkout.name, &token_url);
            let saved = save_entry(s.drives_file.as_deref(), &entry);
            add_slot(
                info,
                app,
                s,
                entry,
                Some(claimed.session.clone()),
                from_dialog,
                true,
            );
            // "We always encrypt": a paid drive's keys and recovery sheet, however late it
            // arrived (a drive claimed at a start shows the sheet then).
            #[cfg(feature = "encryption")]
            crate::encryption::encrypt_new_drive(info, app, s, &drive_id);
            match saved {
                Ok(()) => true,
                Err(problem) => {
                    s.error(Phrase::new("azdrive-add-unsaved-again").arg("problem", problem));
                    false
                }
            }
        }
    };
    if in_drives_file {
        let azlin = crate::periods::azlin_drives(s).remove(&drive_id);
        let job = Job::FinishCheckout {
            keyring: s.keyrings.user().clone(),
            store: s.period_tokens.clone(),
            azlin,
            checkout: checkout.clone(),
            drive_id,
            grant: claimed.bundle.period_tokens.clone(),
            token_url,
        };
        spawn(info, app, s, job);
    }
}

/// The sale of the checkout `checkout_id` could not be recorded in the paid list, when `record`
/// says so: said once, with the drive (the months) delivered all the same - and the customer
/// told to keep the confirmation of the payment, since the receipt AzDrive shows is made from
/// that record.
fn receipt_not_kept(s: &mut DriveState, checkout_id: &str, record: &Recorded) {
    if let Some(text) = receipt_notice(checkout_id, record) {
        s.warn(text);
    }
}

/// What to say of `record`, the record of the checkout `checkout_id`'s payment: nothing when the
/// sale is kept (or was not bought here), else that the receipt was not saved and why.
pub(crate) fn receipt_notice(checkout_id: &str, record: &Recorded) -> Option<Text> {
    let why = record.not_kept()?;
    eprintln!("[azdrive] the receipt of the checkout {checkout_id} was not kept: {why}");
    Some(
        Phrase::new("azdrive-receipt-not-kept")
            .arg("why", l10n::t_label(why))
            .into(),
    )
}

/// A renewal's (or a change of tier's) months were claimed for the drive `drive_id`: said, and
/// a dialog that waited for them closes; the background claims keep their grant with the
/// drive and issue the first month ([`azcloud_kit::pending::finish`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn renewed(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: Option<u64>,
    checkout_id: &str,
    drive_id: &str,
    months: u32,
    change_tier: bool,
    record: &Recorded,
) {
    println!("AZDRIVE_RENEWED {checkout_id} {drive_id} {months}");
    receipt_not_kept(s, checkout_id, record);
    crate::periods::look_after_claim(s, drive_id);
    s.in_flight.retain(|c| c.checkout_id != checkout_id);
    // what the toast may say depends on what the vault will do with the months: read BEFORE the
    // proof below changes what the looks saw (X-DELTA-MONEY2-13)
    let takes = Takes::of(
        change_tier,
        month_due_at_once(
            &s.period_facts(drive_id),
            drive_id,
            crate::actions::now_secs(),
        ),
    );
    // a locked drive: the payment is named in a proof, so it counts at once
    crate::archive::renewed(info, app, s, drive_id, checkout_id);
    crate::cash::claimed(s, checkout_id);
    let name = s.drive_name(&Place::folder(drive_id, ""));
    s.success(bought_text(&name, months, takes));
    if serial.is_some_and(|serial| dialog_of(s, serial).is_some()) {
        cancel(s);
        start_claims(info, app, s);
    }
}

/// The background claims took a checkout off the keyring's list: said once - a cash order's end
/// on the drive list (until it is dismissed) and in the dialog that shows it.
pub(crate) fn checkout_dropped(s: &mut DriveState, checkout_id: &str, why: &str) {
    s.in_flight.retain(|c| c.checkout_id != checkout_id);
    // A checkout in flight that ended: the dialog's machine may order again.
    if let Some(d) = dialog(s) {
        if matches!(&d.pay, PayState::InFlight { checkout_id: id } if id == checkout_id) {
            d.pay = PayState::Choosing;
        }
    }
    if crate::cash::ended(s, checkout_id, why) {
        let text = crate::cash::ended_text(why);
        if let Some(d) = dialog(s) {
            if d.pay.checkout_id() == Some(checkout_id) {
                d.pay = PayState::Choosing;
                d.notice = text.clone();
            }
        }
        s.warn(text);
        return;
    }
    s.warn(
        Phrase::new("azdrive-add-checkout-dropped")
            .arg("checkout", checkout_id)
            .arg("why", l10n::t_label(why)),
    );
}

// ==== Cash by post: a claim code picked up ====

/// "Pick up a paid drive with a claim code"'s Pick up: the code read (a typo is said), its cash
/// checkout onto the keyring's list on a worker thread; then the background claims ask for it.
fn pick_up(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let token_url = s.token.url.clone().unwrap_or_default();
    let keyring = s.keyrings.user().clone();
    let Some(d) = dialog(s) else {
        return;
    };
    if d.busy() {
        return;
    }
    // a join code from another device of the drive goes in the same field
    if let Ok(code) = azcloud_kit::JoinCode::decode(&d.claim_code) {
        d.step = BuyStep::Creating;
        d.notice = t("azdrive-add-joining");
        let serial = d.serial;
        spawn(
            info,
            app,
            s,
            Job::Join {
                serial,
                code,
                token_url,
                keyring,
            },
        );
        return;
    }
    match crate::cash::picked_up(&d.claim_code, &token_url, &d.buy_name) {
        Err(why) => d.notice = why,
        Ok(checkout) => {
            d.step = BuyStep::Creating;
            d.notice = t("azdrive-add-picking-up");
            let serial = d.serial;
            spawn(
                info,
                app,
                s,
                Job::PickUp {
                    serial,
                    checkout,
                    keyring,
                },
            );
        }
    }
}

/// A claim code's checkout is on the keyring's list (or why not): the background claims ask
/// for its drive now, then once a day.
pub(crate) fn picked_up_answered(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: u64,
    checkout: PendingCheckout,
    result: Result<(), String>,
) {
    if let Some(d) = dialog_of(s, serial) {
        d.step = BuyStep::Idle;
        d.notice = match &result {
            Ok(()) => t("azdrive-add-picked-up"),
            Err(why) => t_args(
                "azdrive-add-claim-not-kept",
                &[("why", Arg::from(l10n::t_label(why)))],
            ),
        };
        if result.is_ok() {
            d.claim_code.clear();
        }
    }
    if result.is_err() {
        return;
    }
    println!("AZDRIVE_PICKED_UP {}", checkout.checkout_id);
    crate::cash::upsert(s, checkout);
    start_claims(info, app, s);
}

/// A join code's drive is on this device (or why not): it joins the source list and opens; an
/// encrypted drive takes its key from the code's seal.
pub(crate) fn joined(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    serial: u64,
    code: &azcloud_kit::JoinCode,
    result: Result<azcloud_kit::Joined, String>,
) {
    let joined = match result {
        Ok(joined) => joined,
        Err(why) => {
            if let Some(d) = dialog_of(s, serial) {
                d.step = BuyStep::Idle;
                d.notice = t_args(
                    "azdrive-add-not-joined",
                    &[("why", Arg::from(l10n::t_label(&why)))],
                );
            }
            return;
        }
    };
    let drive_id = joined.drive_id().to_string();
    println!("AZDRIVE_JOINED {drive_id}");
    let token_url = s.token.url.clone().unwrap_or_else(|| code.token_url.clone());
    let name = dialog_of(s, serial)
        .map(|d| d.buy_name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| code.name.clone());
    let entry = joined.bundle.entry_named(&name, &token_url);
    let saved = save_entry(s.drives_file.as_deref(), &entry);
    let from_dialog = dialog_of(s, serial).is_some();
    let in_keyring = joined.saved.is_ok();
    let secret = joined.session.to_keyring_secret();
    add_slot(info, app, s, entry, Some(secret), from_dialog, in_keyring);
    // this computer joined the drive: its own key is registered for a restore, should the drive
    // ever be locked
    crate::archive::register_device_key(info, app, s, &drive_id);
    if let Err(problem) = saved {
        s.error(Phrase::new("azdrive-add-unsaved").arg("problem", problem));
    }
    // the drive key rides in the code, sealed: this device enrols itself with it
    #[cfg(feature = "encryption")]
    {
        if let Some(seal) = code.key_seal.clone() {
            crate::encryption::adopt_join_key(info, app, s, &drive_id, seal, code.key_id.clone());
        }
    }
}

/// The background claims ended: what kept them from asking, if anything, and in how many seconds
/// the next run is due for the checkouts they left with a pace of its own - a receipt awaited, a
/// payment taken back ([`claims_if_due`]).
pub(crate) fn claims_done(s: &mut DriveState, problem: Option<Text>, again_in: Option<u64>) {
    // the clock keeps the run's word (`again_in`) on both of its clocks and says a streak of failing
    // runs once
    let say = s.claims.done(
        problem,
        again_in,
        crate::actions::now_secs(),
        crate::claims_clock::mono_secs(),
    );
    if let Some(problem) = say {
        s.warn(problem);
    }
}

/// The period timer's tick: the background claims start when
/// [`crate::claims_clock::ClaimsClock::due`] says the last run's word has come on either clock and
/// no run goes. A run is one hour at most, and a receipt is
/// awaited for three days, a payment taken back asked about for thirty: without this nothing started
/// the next run before the next start of the app (X-DELTA-MONEY5-4).
pub(crate) fn claims_if_due(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.claims
        .due(crate::actions::now_secs(), crate::claims_clock::mono_secs())
    {
        run_claims_in_background(info, app, s);
    }
}

/// The background claims found the payment of the checkout `checkout_id` taken back: said once
/// in a run. The checkout stays on the keyring's list - the token server puts a payment back when
/// its refund failed or a dispute was won, and its drive then arrives with the claim key the entry
/// keeps - and the claims ask about it once a day for `days` days. It is no checkout in flight any
/// more: the dialog's machine may order again (X-DELTA-MONEY5-1).
pub(crate) fn taken_back(s: &mut DriveState, checkout_id: &str, why: &str, days: u32) {
    s.in_flight.retain(|c| c.checkout_id != checkout_id);
    if let Some(d) = dialog(s) {
        if matches!(&d.pay, PayState::InFlight { checkout_id: id } if id == checkout_id) {
            d.pay = PayState::Choosing;
        }
    }
    eprintln!("[azdrive] the checkout {checkout_id} was taken back: {why}");
    s.warn(
        Phrase::new("azdrive-add-checkout-taken-back")
            .arg("checkout", checkout_id)
            .arg("why", l10n::t_label(why))
            .arg("days", days),
    );
}

/// The buyer is told, once, that the months of the checkout `checkout_id` stopped coming - the token
/// server holds them back for a stop its restore lifts, a payment taken back or a mandate stopped -
/// and that AzDrive keeps what the checkout paid for with the drive and asks about the months a week
/// apart for `days` days. One sentence for both calls that let the entry go ([`Finished::Stopped`],
/// [`Finished::LocalOnly`]).
fn months_stopped(s: &mut DriveState, checkout_id: &str, why: &str, days: u32) {
    s.warn(
        Phrase::new("azdrive-add-months-stopped")
            .arg("checkout", checkout_id)
            .arg("why", why)
            .arg("days", days),
    );
}

/// A claimed checkout finished: off the keyring's list, its period tokens kept - or what kept it
/// there (a failed issue is tried again by the claims and at the next start, quietly).
pub(crate) fn checkout_finished(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    checkout_id: &str,
    result: Result<Option<Finished>, String>,
) {
    match result {
        Ok(None | Some(Finished::Settled)) => {}
        Ok(Some(Finished::Issued { drive_id, count })) => {
            println!("AZDRIVE_PERIOD_TOKENS {checkout_id} {drive_id} {count}");
            // A drive whose free month is nearly gone gets its first paid one at once.
            crate::periods::look_after_claim(s, &drive_id);
        }
        Ok(Some(Finished::Granted { drive_id, why })) => {
            println!("AZDRIVE_PERIOD_TOKENS {checkout_id} {drive_id} 0");
            eprintln!(
                "[azdrive] the first month of the checkout {checkout_id} comes with the drive's \
                 next look: {why}"
            );
            crate::periods::look_after_claim(s, &drive_id);
        }
        // The grant is done as the inner result says; the checkout stays on the keyring's list
        // for its receipt (the token server books the sale a moment after the approval, one in
        // another currency waits for its euros), and the claims ask again.
        Ok(Some(Finished::AwaitsReceipt(inner))) => {
            checkout_finished(info, app, s, checkout_id, Ok(Some(*inner)));
            start_claims(info, app, s);
        }
        Ok(Some(Finished::Receipt(receipt))) => match receipt {
            Receipted::Kept => {
                eprintln!(
                    "[azdrive] the receipt of the checkout {checkout_id} is in the paid list"
                );
            }
            Receipted::Waits(why) => {
                eprintln!("[azdrive] the receipt of the checkout {checkout_id} is awaited: {why}");
            }
            Receipted::LateWaits(why) => {
                eprintln!(
                    "[azdrive] the three days for the receipt of the checkout {checkout_id} are \
                     over and the look at the token server could not be made, so the wait goes on: \
                     {why}"
                );
            }
            Receipted::GaveUp => {
                eprintln!(
                    "[azdrive] the token server named no receipt for the checkout {checkout_id} \
                     within three days: the paid list shows no sale for it"
                );
            }
        },
        Ok(Some(Finished::Dropped(why))) => s.warn(
            Phrase::new("azdrive-add-months-not-fetched")
                .arg("checkout", checkout_id)
                .arg("why", why.as_str()),
        ),
        // The token server's restore of a wrong reversal puts the payment back and the months
        // come: the grant is kept with the drive, its looks ask again a week apart, and the buyer
        // is told so once - by the call that took the entry off the list (X-DELTA-MONEY6-1).
        Ok(Some(Finished::Stopped {
            drive_id,
            why,
            days,
        })) => {
            println!("AZDRIVE_PERIOD_STOPPED {checkout_id} {drive_id}");
            months_stopped(s, checkout_id, &why, days);
        }
        Ok(Some(Finished::Kept(why))) => {
            eprintln!(
                "[azdrive] the period tokens of the checkout {checkout_id} wait for the next \
                 try: {why}"
            );
        }
        // The grant is on this computer, not in the drive's vault yet: the checkout stays in the
        // keyring (claim secret, issue key) and the claims retry it every few seconds.
        Ok(Some(Finished::Waits {
            drive_id,
            count,
            why,
        })) => {
            eprintln!(
                "[azdrive] the paid grant of the checkout {checkout_id} waits for the vault of \
                 the drive {drive_id}: {why}"
            );
            if count > 0 {
                println!("AZDRIVE_PERIOD_TOKENS {checkout_id} {drive_id} {count}");
                crate::periods::look_after_claim(s, &drive_id);
            }
            // A run of the claims that is going keeps asking; one that is not, starts.
            start_claims(info, app, s);
        }
        // Thirty days without a vault of the drive: the grant is in two copies here, and the
        // user is told that the months are on this computer only.
        Ok(Some(Finished::LocalOnly {
            drive_id,
            count,
            why,
            stopped,
        })) => {
            println!("AZDRIVE_PERIOD_TOKENS {checkout_id} {drive_id} {count}");
            let name = s.drive_name(&Place::folder(&drive_id, ""));
            s.warn(
                Phrase::new("azdrive-grant-local-only")
                    .arg("drive", name)
                    .arg("why", why.as_str()),
            );
            // This call lets the entry go, so it says the stop too: the token server stopped issuing
            // the months, and the drive's looks ask about them again (X-DELTA-MONEY7-6).
            if let Some(stop) = stopped {
                println!("AZDRIVE_PERIOD_STOPPED {checkout_id} {drive_id}");
                months_stopped(s, checkout_id, &stop.why, stop.days);
            }
            crate::periods::look_after_claim(s, &drive_id);
        }
        Err(why) => s.error(
            Phrase::new("azdrive-add-checkout-unfinished")
                .arg("checkout", checkout_id)
                .arg("why", l10n::t_label(&why)),
        ),
    }
}
