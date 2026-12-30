//! A drive's next months (AD-02): Renew orders them for the drive in view - under its price
//! lock, or as period tokens only, or another tier for it (decision 5: a bigger one at once, a
//! smaller one at the period's end when the data fits). The look of each Azlin drive brings
//! the reminders 30, 7 and 1 days before the period ends, before the drive turns read-only and
//! before it is closed (a notification once, the bar over the drive while it lasts), and the
//! tier list's news: a price change of the drive's tier is shown and saved as a document in the
//! drive (the durable medium, PRICES.md section 6), a closed tier someone asked about is said
//! when it is sold again. A monthly plan has its cancel button (section 312k BGB).
//!
//! A monthly plan's renewal may need the payer: the bank wants it confirmed (3-D Secure). The
//! token server tells the app that holds the plan's issue key ([`azcloud_kit::TokenServer::plan_action`]).
//! The bar then says so in plain words with the unpaid clock (read-only 14 days after the period
//! ends, locked on day 104) and its button opens the provider's own page. The app asks at each
//! look and when the window gets the focus again; no e-mail is involved. The page link is a secret
//! of the payer: never printed, never shown.
//!
//! On stdout: `AZDRIVE_RENEW_REMINDER <drive> <kind> <days>`, `AZDRIVE_TIER_CHANGED <drive>
//! <tier>`, `AZDRIVE_PRICE_NOTICE <drive> <key>`, `AZDRIVE_TIER_BACK <tier>`,
//! `AZDRIVE_PAYMENT_CONFIRM_WAITING <drive>`, `AZDRIVE_PAYMENT_CONFIRM_OPENED <drive>`,
//! `AZDRIVE_PAYMENT_CONFIRMED <drive>`.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use azcloud_kit::{
    azlin_contract::{
        banner, standing, ActionAnswer, Cents, DeadlineKind, ScheduledChange, Standing, TierId,
        Urgency,
    },
    Reminder, Tiers,
};
use azul::{callbacks::ButtonOnClickCallbackType, prelude::*, str::String as AzString};
use azul_appkit::l10n::{label, t_args, Arg, Phrase};
use azul_storage::time::iso8601;
use serde::{Deserialize, Serialize};

use crate::{
    ids,
    jobs::{Job, NoticeDrive},
    pay_words, spawn, DriveState,
};

/// `price` as the window writes money.
fn show(price: Cents) -> String {
    pay_words::show(&price)
}

/// What this computer paid for a drive's price lock: the months and what they cost, from the
/// paid list ([`azcloud_kit::pending::PaidList`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockPaid {
    pub months: u32,
    pub price: Cents,
}

/// A drive's price lock, as the dialog knows it. A renewal under a lock pays that ladder
/// version's price in the earlier checkout's currency, or today's when lower (PRICES.md): the
/// price is the token server's, and the app can say it only for the months this computer paid
/// for the lock, or once the token server has said it. Any other number it could show - today's
/// list price - is not what is charged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockSeen {
    pub paid: Option<LockPaid>,
}

impl LockSeen {
    /// The lock's price for `months`, when this computer paid for the lock for as many months.
    #[must_use]
    pub(crate) fn price_for(&self, months: u32) -> Option<Cents> {
        self.paid
            .as_ref()
            .filter(|paid| paid.months == months)
            .map(|paid| paid.price.clone())
    }
}

/// The drive a Renew dialog is for: its id, its name, its tier now and that tier's quota, and
/// the price lock of that tier (`None`: the drive has none and pays today's price).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenewFor {
    pub drive_id: String,
    pub name: String,
    pub tier: String,
    pub quota_bytes: u64,
    pub lock: Option<LockSeen>,
    /// Why the drive's vaults could not be read at its last look: whether it has a price lock is
    /// not known then, and the renewal waits (a lock that is not seen is not "no lock", and
    /// today's price is not what a lock charges).
    pub lock_unread: Option<String>,
}

/// What a Renew checkout buys: months for `drive_id`, whose tier is `tier` now - its next
/// months, or (`change_tier`) the chosen tier for it, a bigger one when `upgrade`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenewOrder {
    pub drive_id: String,
    pub tier: String,
    pub change_tier: bool,
    pub upgrade: bool,
}

/// What a drive's change of tier came to at its last look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChangeSeen {
    /// A smaller tier is taken from `from` on (seconds since 1970).
    Waits { from: u64 },
    /// The stored bytes do not fit the smaller tier.
    DoesNotFit { stored: u64, quota: u64 },
    /// Done: the drive is on `tier`.
    Changed { tier: String, credited_days: Option<u32> },
}

/// What the look at one drive saw for its next months.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RenewalSeen {
    /// The drive's tier and quota as the token server said.
    pub tier: Option<String>,
    pub quota_bytes: Option<u64>,
    /// The reminder due now; `notify`: said for the first time (a notification).
    pub reminder: Option<Reminder>,
    pub notify: bool,
    pub change: Option<ChangeSeen>,
    /// A running monthly plan's checkout: its cancel button.
    pub plan: Option<String>,
    /// What the token server last said of the plan's open action (the bank wants a renewal
    /// confirmed). `None`: not asked yet, or no answer. The page link in it is the payer's secret:
    /// it is shown to the payer and never printed.
    pub action: Option<ActionAnswer>,
    /// The drive's paid period ends then (seconds since 1970): where the unpaid clock starts.
    pub period_until: Option<u64>,
    /// When the plan's action was asked (seconds since 1970): the pace of the asking.
    pub asked_at: Option<u64>,
    /// The tier and the signed ladder version of the drive's price lock.
    pub lock: Option<(String, Option<u64>)>,
    /// What this computer paid for that lock, when it paid for it (the paid list).
    pub lock_paid: Option<LockPaid>,
    /// Why the drive's vaults were not all read, when they were not: `lock` and `plan` are then
    /// what could be read, not the whole.
    pub lock_unread: Option<String>,
}

/// A reminder's words: what ends at its time for the drive `drive`, and Renew.
#[must_use]
pub(crate) fn reminder_text(drive: &str, reminder: &Reminder) -> Phrase {
    let key = match reminder.kind {
        DeadlineKind::ReadOnlyStart => "azdrive-renew-read-only",
        DeadlineKind::ReadOnlyEnd => "azdrive-renew-closing",
        _ => "azdrive-renew-period-end",
    };
    Phrase::new(key)
        .arg("drive", drive)
        .arg("at", day_of(reminder.at))
        .arg("days", reminder.days_before)
}

/// When the months a renewal bought take effect - what the drive's vault will do with them -,
/// which is what the toast of the claim may say of them (X-DELTA-MONEY2-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takes {
    /// The drive's paid period runs on past the week the vault redeems a month ahead
    /// ([`azcloud_kit::period::REDEEM_AHEAD_SECS`]): each month is redeemed a week before the
    /// period ends.
    AWeekBefore,
    /// The drive's paid period has ended, or ends within that week: the first look at the drive
    /// (ten minutes to six hours after the claim) redeems the first month at once - `due` is true
    /// for an end in the past or within the week -, and each next one a week before the end that
    /// made.
    AtTheNextLook,
    /// Bought to move the drive to its tier: the first look at the drive applies the change - a
    /// bigger tier at once, a smaller one from a week before the period's end, when the data
    /// fits ([`azcloud_kit::period::change_due`]) - and says which.
    MovesTier,
}

impl Takes {
    /// What a renewal bought as `change_tier` for a drive whose next month is `month_due` (its
    /// period has ended or ends within the week, as the last look saw it: [`month_due_at_once`])
    /// does.
    #[must_use]
    pub(crate) fn of(change_tier: bool, month_due: bool) -> Takes {
        if change_tier {
            Takes::MovesTier
        } else if month_due {
            Takes::AtTheNextLook
        } else {
            Takes::AWeekBefore
        }
    }
}

/// What the toast of a claimed renewal reads of the window: the two maps the looks fill and the
/// drive's id at the token server. Borrowed from the state by [`DriveState::period_facts`]; a test
/// builds it from the maps (X-DELTA-INTEGRITY3-20: the state itself is a window's).
pub(crate) struct PeriodFacts<'a> {
    /// The drives the looks found past their paid period (in grace, read-only or locked), by
    /// AzDrive's id or the drive's id at the token server.
    pub archives: &'a HashMap<String, crate::archive::Seen>,
    /// What each look saw of a drive's next months, by AzDrive's id.
    pub renewals: &'a HashMap<String, RenewalSeen>,
    /// The drive's id at the token server, when its slot has one.
    pub azlin_id: Option<String>,
}

impl PeriodFacts<'_> {
    /// Whether the paid period of the drive `drive_id` (AzDrive's id) had ended when it was last
    /// looked at - it is in its grace, read-only or locked: the months bought for it are then
    /// redeemed at its first look, not a week before an end that has passed.
    #[must_use]
    pub(crate) fn period_ended(&self, drive_id: &str) -> bool {
        self.archives.contains_key(drive_id)
            || self
                .azlin_id
                .as_deref()
                .is_some_and(|azlin_id| self.archives.contains_key(azlin_id))
    }
}

/// Whether the first look at the drive `drive_id` redeems a month at once, as the looks last saw
/// the drive at `now` (seconds since 1970): its paid period has ended ([`PeriodFacts::period_ended`]:
/// grace, read-only or locked), or its period's end is within the week the vault redeems a month
/// ahead - the reminder of its end, which a look keeps while the vault holds no month for the
/// drive. A drive no look saw ends no sooner than the sentence says, which is the common case.
#[must_use]
pub(crate) fn month_due_at_once(facts: &PeriodFacts<'_>, drive_id: &str, now: u64) -> bool {
    facts.period_ended(drive_id)
        || facts
            .renewals
            .get(drive_id)
            .and_then(|seen| seen.reminder.as_ref())
            .is_some_and(|reminder| match reminder.kind {
                DeadlineKind::PeriodEnd => {
                    reminder.at <= now.saturating_add(azcloud_kit::period::REDEEM_AHEAD_SECS)
                }
                // a later deadline is named only once the period has ended
                _ => true,
            })
}

/// The toast of a claimed renewal of `months` for the drive `drive`: what was bought and when the
/// drive's vault adds it - never "a week before the paid period ends" for months that are added
/// at the next look.
#[must_use]
pub(crate) fn bought_text(drive: &str, months: u32, takes: Takes) -> Phrase {
    let key = match takes {
        Takes::AWeekBefore => "azdrive-months-renewed",
        Takes::AtTheNextLook => "azdrive-months-renewed-next-look",
        Takes::MovesTier => "azdrive-tier-change-bought",
    };
    Phrase::new(key).arg("months", months).arg("drive", drive)
}

/// A change of tier's words for the drive `drive`.
#[must_use]
pub(crate) fn change_text(drive: &str, change: &ChangeSeen) -> Phrase {
    match change {
        ChangeSeen::Waits { from } => Phrase::new("azdrive-tier-change-waits")
            .arg("drive", drive)
            .arg("at", day_of(*from)),
        ChangeSeen::DoesNotFit { stored, quota } => Phrase::new("azdrive-tier-change-too-full")
            .arg("drive", drive)
            .arg("free", azcloud_kit::usage::size_text(stored.saturating_sub(*quota))),
        ChangeSeen::Changed {
            tier,
            credited_days,
        } => Phrase::new("azdrive-tier-changed")
            .arg("drive", drive)
            .arg("tier", tier.as_str())
            .arg("days", i64::from(credited_days.unwrap_or(0))),
    }
}

/// `YYYY-MM-DD` of `at` (seconds since 1970).
fn day_of(at: u64) -> String {
    iso8601(at).chars().take(10).collect()
}

/// What a full drive of `quota_bytes` can be offered besides freeing space (Q2): the smallest
/// tier on sale that is bigger, when the tier list is known and has one.
#[must_use]
pub(crate) fn space_offer(quota_bytes: u64, tiers: Option<&Tiers>) -> Option<String> {
    tiers?
        .tiers
        .iter()
        .filter(|t| t.quota_bytes > quota_bytes)
        .min_by_key(|t| t.quota_bytes)
        .map(|t| t.id.clone())
}

/// A notice of an announced price change, and the document it is saved as in the drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PriceNotice {
    pub id: u64,
    /// Where it is saved in the drive (`Azlin notices/2026-12-01 price change 100GB.txt`).
    pub key: String,
    pub text: String,
}

/// The notices of `changes` for a drive of `tier` whose price lock is of the ladder version
/// `version`: the changes from that version that move or end the tier's price. A lock from
/// before the signed ladders has none: its renewals pay today's price, which the dialog shows.
#[must_use]
pub(crate) fn price_notices(
    changes: &[ScheduledChange],
    tier: &str,
    version: Option<u64>,
) -> Vec<PriceNotice> {
    let (Some(version), Ok(tier_id)) = (version, TierId::parse(tier)) else {
        return Vec::new();
    };
    changes
        .iter()
        .filter(|c| c.from_version == version)
        .filter_map(|c| {
            let price = c.prices.get(&tier_id)?;
            let at = c.effective_at.as_str().chars().take(10).collect::<String>();
            let text = match price.as_ref().and_then(|p| p.iter().next()) {
                Some((currency, wire)) => {
                    let monthly = if wire.month_cents > 0 {
                        t_args(
                            "azdrive-pay-a-month",
                            &[(
                                "price",
                                Arg::from(show(Cents {
                                    amount: wire.month_cents,
                                    currency: currency.clone(),
                                })),
                            )],
                        )
                    } else {
                        t_args(
                            "azdrive-pay-a-year",
                            &[(
                                "price",
                                Arg::from(show(Cents {
                                    amount: wire.year_cents,
                                    currency: currency.clone(),
                                })),
                            )],
                        )
                    };
                    t_args(
                        "azdrive-price-notice-new",
                        &[
                            ("tier", Arg::from(tier)),
                            ("at", Arg::from(at.clone())),
                            ("price", Arg::from(monthly)),
                            ("note", Arg::from(c.note.as_str())),
                        ],
                    )
                }
                None => t_args(
                    "azdrive-price-notice-ends",
                    &[
                        ("tier", Arg::from(tier)),
                        ("at", Arg::from(at.clone())),
                        ("note", Arg::from(c.note.as_str())),
                    ],
                ),
            };
            Some(PriceNotice {
                id: c.id,
                key: format!("Azlin notices/{at} price change {tier}.txt"),
                text,
            })
        })
        .collect()
}

/// The price notices a drive was shown (their change ids), so each is shown and saved once:
/// `<dir>/<drive id>.notices.json`.
pub(crate) struct NoticeLog {
    path: PathBuf,
}

#[derive(Default, Serialize, Deserialize)]
struct NoticeFile {
    #[serde(default)]
    shown: Vec<u64>,
}

/// The file the price notices of the drive `drive_id` are kept in, in the folder `dir` of the
/// period tokens: `<dir>/<drive id>.notices.json`, the id's letters, digits, `_` and `-`. The one
/// place the name is spelled; Remove drive asks it (`footprint.rs`).
pub(crate) fn notices_file(dir: &Path, drive_id: &str) -> PathBuf {
    let file: String = drive_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    dir.join(format!("{file}.notices.json"))
}

impl NoticeLog {
    pub(crate) fn new(dir: &Path, drive_id: &str) -> NoticeLog {
        NoticeLog {
            path: notices_file(dir, drive_id),
        }
    }

    /// Whether the change `id` is shown for the first time (it is marked shown then).
    pub(crate) fn first_time(&self, id: u64) -> Result<bool, String> {
        let mut file: NoticeFile = match std::fs::read_to_string(&self.path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => NoticeFile::default(),
            Err(e) => return Err(e.to_string()),
        };
        if file.shown.contains(&id) {
            return Ok(false);
        }
        file.shown.push(id);
        let text = serde_json::to_string(&file).map_err(|e| e.to_string())?;
        // In the folder of the period tokens, so as private as they are; a power cut leaves the old
        // list or the new one, never an empty file that shows every notice again.
        azul_storage::durable::replace(
            &self.path,
            text.as_bytes(),
            azul_storage::durable::Mode::Private,
        )
        .map_err(|e| e.to_string())?;
        Ok(true)
    }
}

/// The closed tiers someone asked to be told about ("Notify me"), kept on this
/// computer only (D37: Azlin holds no address to tell).
#[derive(Debug, Clone)]
pub(crate) struct Waitlist {
    path: PathBuf,
}

#[derive(Default, Serialize, Deserialize)]
struct WaitlistFile {
    #[serde(default)]
    tiers: Vec<String>,
}

impl Waitlist {
    /// The list in `dir` (`waitlist.json`).
    #[must_use]
    pub(crate) fn new(dir: &Path) -> Waitlist {
        Waitlist {
            path: dir.join("waitlist.json"),
        }
    }

    fn read(&self) -> Result<WaitlistFile, String> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(WaitlistFile::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write(&self, file: &WaitlistFile) -> Result<(), String> {
        let text = serde_json::to_string(file).map_err(|e| e.to_string())?;
        azul_storage::durable::replace(
            &self.path,
            text.as_bytes(),
            azul_storage::durable::Mode::Private,
        )
        .map_err(|e| e.to_string())
    }

    /// Keeps `tier` until it is sold again.
    pub(crate) fn add(&self, tier: &str) -> Result<(), String> {
        let mut file = self.read()?;
        if !file.tiers.iter().any(|t| t == tier) {
            file.tiers.push(tier.to_string());
            self.write(&file)?;
        }
        Ok(())
    }

    /// The tiers of the list `tiers` sells again: said once, they leave the list.
    pub(crate) fn back_on_sale(&self, tiers: &Tiers) -> Result<Vec<String>, String> {
        let mut file = self.read()?;
        let (back, closed): (Vec<String>, Vec<String>) = file
            .tiers
            .drain(..)
            .partition(|id| tiers.tiers.iter().any(|t| &t.id == id));
        if !back.is_empty() {
            file.tiers = closed;
            self.write(&file)?;
        }
        Ok(back)
    }
}

// ==== A renewal the bank wants confirmed ====

/// How often the plan's action is asked again on resume while it waits for the payer: the payer
/// comes back from the bank's page and the banner should go at once.
pub(crate) const ASK_WAITING_SECS: u64 = 30;
/// How often it is asked on resume when nothing waits: the daily look asks it too.
pub(crate) const ASK_IDLE_SECS: u64 = 600;
/// The most plans asked on one resume: a window has a handful of drives.
pub(crate) const MAX_ASKS_AT_ONCE: usize = 16;

/// Whether the plan seen in `seen` is asked now (`now`, seconds since 1970): it has a plan, and
/// its last ask is older than the pace.
#[must_use]
pub(crate) fn ask_due(seen: &RenewalSeen, now: u64) -> bool {
    if seen.plan.is_none() {
        return false;
    }
    let every = if seen.action.as_ref().is_some_and(ActionAnswer::needs_payer) {
        ASK_WAITING_SECS
    } else {
        ASK_IDLE_SECS
    };
    // an ask stamped in the future (the clock was set back) is asked again, not waited for
    seen.asked_at.is_none_or(|at| at > now || at.saturating_add(every) <= now)
}

/// A look that got no answer about the plan says nothing: the answer the window had stays, for the
/// same plan. A banner that flickers off when the network is gone would send the payer away.
#[must_use]
pub(crate) fn keep_known_action(old: Option<&RenewalSeen>, mut new: RenewalSeen) -> RenewalSeen {
    if new.action.is_none() && new.plan.is_some() {
        if let Some(old) = old.filter(|old| old.plan == new.plan) {
            new.action = old.action.clone();
        }
    }
    new
}

/// What a new answer about a plan's action changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActionMove {
    /// Nothing the payer needs to hear.
    Same,
    /// The bank now wants a renewal confirmed.
    Asked,
    /// What waited is paid: nothing waits any more.
    Confirmed,
}

/// How the answer `after` differs from the one before it, for what is said once. A plan that
/// ended is not a confirmation.
#[must_use]
pub(crate) fn action_move(before: Option<&ActionAnswer>, after: Option<&ActionAnswer>) -> ActionMove {
    let was = before.is_some_and(ActionAnswer::needs_payer);
    match after {
        Some(answer) if answer.needs_payer() && !was => ActionMove::Asked,
        Some(ActionAnswer::Nothing) if was => ActionMove::Confirmed,
        _ => ActionMove::Same,
    }
}

/// The banner's words for a plan that waits for its payer: the bank wants the month confirmed,
/// and how far the unpaid clock is (the contract's: read-only 14 days after the period ends,
/// locked on day 104). A confirmation made at any time pays the month.
#[must_use]
pub(crate) fn confirm_phrase(drive: &str, period_until: Option<u64>, now: u64) -> Phrase {
    let until = period_until.and_then(|at| i64::try_from(at).ok());
    let at = i64::try_from(now).unwrap_or(i64::MAX);
    let day = |secs: i64| day_of(u64::try_from(secs).unwrap_or(0));
    let phrase = |key: &str| Phrase::new(key).arg("drive", drive);
    let shown = banner(until, at);
    match (shown.urgency, until.map(|u| standing(u, at))) {
        (Urgency::Warning, Some(Standing::Writable { read_only_at, locked_at })) => {
            phrase("azdrive-confirm-warning")
                .arg("readonly", day(read_only_at))
                .arg("locked", day(locked_at))
        }
        (Urgency::Alarm, Some(Standing::ReadOnly { locked_at })) => {
            phrase("azdrive-confirm-alarm").arg("locked", day(locked_at))
        }
        (Urgency::Locked, _) => phrase("azdrive-confirm-locked"),
        _ => phrase("azdrive-confirm-notice"),
    }
}

/// The longest address of the provider's page the app hands to the system's opener.
const MAX_PAGE_URL: usize = 2048;
/// The hosts on this computer whose `http` pages are opened too. They are the local test stack's.
static LOCAL_PAGE_HOSTS: [&str; 3] = ["http://127.0.0.1", "http://localhost", "http://[::1]"];

/// Whether `url` may go to the system's opener. It must be an `https` address, or an `http` page
/// on this computer for the local test stack. It must have no space or control character. It must
/// not be longer than [`MAX_PAGE_URL`]. The token server checks the same. The app does not trust
/// that: the opener would start whatever it is given.
#[must_use]
pub(crate) fn page_is_openable(url: &str) -> bool {
    let local = LOCAL_PAGE_HOSTS
        .iter()
        .any(|host| url.strip_prefix(host).is_some_and(|rest| rest.starts_with([':', '/'])));
    (url.starts_with("https://") || local)
        && url.len() <= MAX_PAGE_URL
        && url.bytes().all(|b| b.is_ascii_graphic())
}

/// The page the payer's button opens. It is the provider's own, from the plan's waiting answer.
/// Nothing when nothing waits, and nothing when the address is not one to open.
#[must_use]
pub(crate) fn page_to_open(seen: Option<&RenewalSeen>) -> Option<&str> {
    match seen?.action.as_ref()? {
        ActionAnswer::NeedsConfirmation { url, .. } => {
            Some(url.expose()).filter(|page| page_is_openable(page))
        }
        _ => None,
    }
}

/// What the window says of a changed answer, once: a notification when the bank first asks, a
/// toast when the payment is confirmed. Stdout: `AZDRIVE_PAYMENT_CONFIRM_WAITING <drive>`,
/// `AZDRIVE_PAYMENT_CONFIRMED <drive>`; never the page link.
fn said_action(
    info: &mut CallbackInfo,
    s: &mut DriveState,
    drive_id: &str,
    before: Option<&ActionAnswer>,
    after: Option<&ActionAnswer>,
) -> ActionMove {
    let moved = action_move(before, after);
    let name = s.drive_name(&crate::browse::Place::folder(drive_id, ""));
    match (moved, after) {
        (ActionMove::Asked, Some(ActionAnswer::NeedsConfirmation { since, .. })) => {
            println!("AZDRIVE_PAYMENT_CONFIRM_WAITING {drive_id}");
            let said = Phrase::new("azdrive-confirm-notify").arg("drive", name.as_str());
            let body = azul_appkit::l10n::translate_text(info, &said.into());
            info.post_notification(
                azul::notification::Notification::create(
                    format!("azdrive-confirm-{drive_id}-{}", since.as_str()),
                    "AzDrive",
                )
                .with_body(body),
            );
        }
        (ActionMove::Confirmed, _) => {
            println!("AZDRIVE_PAYMENT_CONFIRMED {drive_id}");
            s.success(Phrase::new("azdrive-confirm-done").arg("drive", name.as_str()));
        }
        _ => {}
    }
    moved
}

/// The token server's address of the Azlin drive `drive_id`.
fn token_url_of(s: &DriveState, drive_id: &str) -> Option<String> {
    let fallback = s.token.url.clone();
    s.slots
        .iter()
        .filter_map(|slot| crate::periods::azlin_drive(&slot.entry, fallback.as_deref()))
        .find(|(id, _)| id == drive_id)
        .map(|(_, token_url)| token_url)
}

/// Asks every plan that is due (see [`ask_due`]): on resume, when the window gets the focus
/// again. The answers come as [`crate::jobs::Outcome::PlanAction`].
pub(crate) fn ask_plans(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, now: u64) {
    let due: Vec<(String, String)> = s
        .renewals
        .iter()
        .filter(|(_, seen)| ask_due(seen, now))
        .filter_map(|(drive_id, seen)| Some((drive_id.clone(), seen.plan.clone()?)))
        .take(MAX_ASKS_AT_ONCE)
        .collect();
    for (drive_id, checkout_id) in due {
        let Some(token_url) = token_url_of(s, &drive_id) else {
            continue;
        };
        // marked at once: no second ask goes out while this one is on its way
        if let Some(seen) = s.renewals.get_mut(&drive_id) {
            seen.asked_at = Some(now);
        }
        let azlin = crate::periods::azlin_drives(s).get(&drive_id).cloned();
        let job = Job::PlanAction {
            token_url,
            store: s.period_tokens.clone(),
            azlin,
            drive_id,
            checkout_id,
        };
        spawn(info, app, s, job);
    }
}

/// The window got the focus again: the payer may be back from the bank's page.
pub(crate) extern "C" fn on_window_focus(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut s) = data.downcast_mut::<DriveState>() else {
        return Update::DoNothing;
    };
    ask_plans(&mut info, &app, &mut s, crate::actions::now_secs());
    Update::DoNothing
}

/// The plan's action answered for `drive_id`. An answer that is none changes nothing the payer
/// hears; a confirmed payment is looked at again at once (its month, its period).
pub(crate) fn plan_action_seen(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    result: Result<ActionAnswer, String>,
) {
    let answer = match result {
        Ok(answer) => answer,
        Err(why) => {
            eprintln!("[azdrive] the plan of {drive_id} was not asked: {why}");
            return;
        }
    };
    let before = s.renewals.get(drive_id).and_then(|seen| seen.action.clone());
    let seen = s.renewals.entry(drive_id.to_string()).or_default();
    seen.action = Some(answer.clone());
    seen.asked_at = Some(crate::actions::now_secs());
    if said_action(info, s, drive_id, before.as_ref(), Some(&answer)) == ActionMove::Confirmed {
        crate::periods::start_redemptions(info, app, s, Some(drive_id));
    }
}

/// What the Confirm button carries.
struct ConfirmRef {
    app: RefAny,
    drive_id: String,
}

extern "C" fn on_confirm_payment(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, drive_id)) = data
        .downcast_ref::<ConfirmRef>()
        .map(|r| (r.app.clone(), r.drive_id.clone()))
    else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<DriveState>() else {
        return Update::DoNothing;
    };
    confirm_payment(&mut s, &drive_id);
    Update::RefreshDom
}

/// Opens the provider's page for the plan of `drive_id`. The link is the payer's secret: it goes
/// to the system's opener and nowhere else, and the words here never carry it.
fn confirm_payment(s: &mut DriveState, drive_id: &str) {
    let Some(page) = page_to_open(s.renewals.get(drive_id)).map(str::to_string) else {
        return;
    };
    match azul_appkit::files::open_link(&page) {
        Ok(()) => {
            println!("AZDRIVE_PAYMENT_CONFIRM_OPENED {drive_id}");
            // the next resume asks at once: the payer is probably back from the page
            if let Some(seen) = s.renewals.get_mut(drive_id) {
                seen.asked_at = None;
            }
            s.info(Phrase::new("azdrive-confirm-opened"));
        }
        Err(_) => {
            // the opener's sentence names the link: not shown, not printed
            eprintln!("[azdrive] the bank's page of {drive_id} could not be opened");
            s.error(Phrase::new("azdrive-confirm-not-opened"));
        }
    }
}

// ==== The window ====

/// The bar over the drive in view while a reminder or a change of tier is due for it: what
/// ends or waits, Renew, and for a monthly plan its cancel button.
#[must_use]
pub(crate) fn renewal_bar(s: &DriveState, app: &RefAny) -> Option<Dom> {
    let drive_id = s.current_drive_id()?;
    let seen = s.renewals.get(&drive_id)?;
    let name = s.drive_name(&crate::browse::Place::folder(&drive_id, ""));
    let waiting = seen.action.as_ref().is_some_and(ActionAnswer::needs_payer);
    let phrase = match (waiting, &seen.change, &seen.reminder) {
        (true, _, _) => confirm_phrase(&name, seen.period_until, crate::actions::now_secs()),
        (false, Some(change), _) => change_text(&name, change),
        (false, None, Some(reminder)) => reminder_text(&name, reminder),
        (false, None, None) => return None,
    };
    let text = azul_appkit::l10n::t_phrase(&phrase);
    let mut bar = Dom::create_div()
        .with_id(ids::RENEWAL_BAR)
        .with_css(
            "display: flex; flex-direction: row; align-items: center; padding: 8px 12px; \
             background: #E8F1FB; color: #0B2A4A;",
        )
        .with_child(
            Dom::create_div()
                .with_css("flex-grow: 1; margin-right: 12px;")
                .with_child(Dom::create_span_with_text(AzString::from(text))),
        );
    let button = |key: &str, id: AzString, plan: bool| {
        Button::create(label(key))
            .with_on_click(
                RefAny::new(RenewRef {
                    app: app.clone(),
                    drive_id: drive_id.clone(),
                    plan,
                }),
                on_renew as ButtonOnClickCallbackType,
            )
            .dom()
            .with_id(id)
    };
    if waiting {
        // a second checkout now would pay the month twice: the bank's page is the way
        bar.add_child(
            Button::create(label("azdrive-confirm-payment"))
                .with_on_click(
                    RefAny::new(ConfirmRef {
                        app: app.clone(),
                        drive_id: drive_id.clone(),
                    }),
                    on_confirm_payment as ButtonOnClickCallbackType,
                )
                .dom()
                .with_id(ids::RENEWAL_CONFIRM_PAYMENT),
        );
    } else {
        bar.add_child(button("azdrive-renew", ids::RENEWAL_RENEW, false));
    }
    if seen.plan.is_some() {
        bar.add_child(button("azdrive-plan-cancel", ids::RENEWAL_CANCEL_PLAN, true));
    }
    Some(bar)
}

/// What Renew and Cancel plan carry.
struct RenewRef {
    app: RefAny,
    drive_id: String,
    plan: bool,
}

extern "C" fn on_renew(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, drive_id, plan)) = data
        .downcast_ref::<RenewRef>()
        .map(|r| (r.app.clone(), r.drive_id.clone(), r.plan))
    else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut s) = app.downcast_mut::<DriveState>() else {
        return Update::DoNothing;
    };
    if plan {
        cancel_plan(&mut info, &handle, &mut s, &drive_id);
    } else {
        open_renew(&mut info, &handle, &mut s, &drive_id);
    }
    Update::RefreshDom
}

/// Opens Buy storage for the drive `drive_id`'s next months, on its tier.
pub(crate) fn open_renew(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    let seen = s.renewals.get(drive_id).cloned().unwrap_or_default();
    let usage_quota = s.usage.get(drive_id).map(|u| u.usage().quota);
    let renew = RenewFor {
        drive_id: drive_id.to_string(),
        name: s.drive_name(&crate::browse::Place::folder(drive_id, "")),
        tier: seen.tier.unwrap_or_else(|| azcloud_kit::token::DEFAULT_TIER.to_string()),
        quota_bytes: seen.quota_bytes.or(usage_quota).unwrap_or(0),
        lock: seen.lock.as_ref().map(|_| LockSeen {
            paid: seen.lock_paid.clone(),
        }),
        lock_unread: seen.lock_unread.clone(),
    };
    println!("AZDRIVE_RENEW_OPEN {drive_id}");
    crate::add_flow::open_renewing(info, app, s, renew);
}

/// Ends the drive's monthly plan: the token server stops the payments, the months paid stay.
fn cancel_plan(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    let Some(checkout_id) = s.renewals.get(drive_id).and_then(|r| r.plan.clone()) else {
        return;
    };
    let Some(token_url) = token_url_of(s, drive_id) else {
        return;
    };
    let azlin = crate::periods::azlin_drives(s).get(drive_id).cloned();
    let job = Job::CancelPlan {
        token_url,
        store: s.period_tokens.clone(),
        azlin,
        drive_id: drive_id.to_string(),
        checkout_id,
    };
    spawn(info, app, s, job);
}

/// A monthly plan's cancel answered.
pub(crate) fn plan_cancelled(s: &mut DriveState, drive_id: &str, result: Result<(), String>) {
    match result {
        Ok(()) => {
            println!("AZDRIVE_PLAN_CANCELLED {drive_id}");
            if let Some(seen) = s.renewals.get_mut(drive_id) {
                seen.plan = None;
            }
            s.info(Phrase::new("azdrive-plan-cancelled"));
        }
        Err(why) => s.error(Phrase::new("azdrive-plan-not-cancelled").arg("why", why.as_str())),
    }
}

/// What the looks saw of each drive's next months: kept for the bar; a first reminder is a
/// notification; a change of tier done is said; a price change of the drive's tier is shown
/// and saved in the drive once ([`price_notices`]).
pub(crate) fn renewals_seen(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    seen: Vec<(String, RenewalSeen)>,
) {
    for (drive_id, renewal) in seen {
        let name = s.drive_name(&crate::browse::Place::folder(&drive_id, ""));
        if let (Some(reminder), true) = (&renewal.reminder, renewal.notify) {
            println!(
                "AZDRIVE_RENEW_REMINDER {drive_id} {:?} {}",
                reminder.kind, reminder.days_before
            );
            let body = azul_appkit::l10n::translate_text(info, &reminder_text(&name, reminder).into());
            info.post_notification(
                azul::notification::Notification::create(
                    format!("azdrive-renew-{drive_id}-{}-{}", reminder.at, reminder.days_before),
                    "AzDrive",
                )
                .with_body(body),
            );
        }
        if let Some(change @ ChangeSeen::Changed { tier, .. }) = &renewal.change {
            println!("AZDRIVE_TIER_CHANGED {drive_id} {tier}");
            s.success(change_text(&name, change));
        }
        // The news are Azlin's: a tier of the same name at another operator has prices of its own.
        let azlins = s.slots.iter().any(|slot| slot.entry.azlin() == Some(drive_id.as_str()) && slot.entry.operator().is_none());
        let notices = match (&s.tier_news, &renewal.lock) {
            (Some(news), Some((tier, version))) if azlins => price_notices(&news.changes, tier, *version),
            _ => Vec::new(),
        };
        save_notices(info, app, s, &drive_id, notices);
        // a look that got no answer about the plan keeps what the window knew
        let before = s.renewals.get(&drive_id).and_then(|old| old.action.clone());
        let renewal = keep_known_action(s.renewals.get(&drive_id), renewal);
        said_action(info, s, &drive_id, before.as_ref(), renewal.action.as_ref());
        s.renewals.insert(drive_id, renewal);
    }
}

/// The drive of the Azlin drive `drive_id` (its id at the token server) a notice is written to: THE
/// ENCRYPTION'S GATE of the slot that holds it, and no other drive - not the bytes below it, not the plain
/// bucket the keys live in (`AutoEncrypted::bucket`), not the Azlin drive's own handle. The type says so
/// (`Job::SaveNotice` takes a [`NoticeDrive`], which a plain drive is not), and a notice is never written in
/// the clear into an encrypted drive's bucket (X-DELTA-AZDRIVE-KEYS-4). `None` for a drive that is not open:
/// nothing is marked as saved then (X-DELTA-STRUCT3-13: the choice was a function of the window's state that
/// no test could call).
pub(crate) fn notice_drive_in(slots: &[crate::Slot], drive_id: &str) -> Option<NoticeDrive> {
    #[cfg(feature = "encryption")]
    {
        slots
            .iter()
            .find(|slot| slot.entry.azlin().is_some_and(|id| id == drive_id))
            .and_then(|slot| slot.auto.clone())
    }
    // No Azlin drive opens without the encryption (`Slot::open` refuses it), so there is none to write to.
    #[cfg(not(feature = "encryption"))]
    {
        let _ = (slots, drive_id);
        None
    }
}

/// Saves each notice not saved before as a document in the drive `drive_id` and shows it.
///
/// A build without the encryption opens no Azlin drive, so `notice_drive_in` has none for it and the rest
/// is never reached (the type of the drive has no value there: the compiler sees the code after it as
/// unreachable, which is the point).
#[cfg_attr(not(feature = "encryption"), allow(unreachable_code, unused_variables))]
fn save_notices(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    notices: Vec<PriceNotice>,
) {
    let Some(drive) = notice_drive_in(&s.slots, drive_id) else {
        return;
    };
    let log = NoticeLog::new(s.period_tokens.dir(), drive_id);
    for notice in notices {
        // A notice that cannot be marked is shown at the next look again, never lost.
        if !log.first_time(notice.id).unwrap_or(false) {
            continue;
        }
        println!("AZDRIVE_PRICE_NOTICE {drive_id} {}", notice.key);
        s.warn(azul_appkit::l10n::Text::from(notice.text.clone()));
        let job = Job::SaveNotice {
            drive: drive.clone(),
            key: notice.key,
            text: notice.text,
        };
        spawn(info, app, s, job);
    }
}

/// The tier list the looks read: kept (a full drive's offer, the price notices); the closed
/// tiers someone asked about that are sold again are said.
pub(crate) fn tier_news_seen(info: &mut CallbackInfo, s: &mut DriveState, news: azcloud_kit::TierNews) {
    let back = Waitlist::new(s.period_tokens.dir())
        .back_on_sale(&news.tiers)
        .unwrap_or_default();
    for tier in back {
        println!("AZDRIVE_TIER_BACK {tier}");
        let said = Phrase::new("azdrive-tier-back").arg("tier", tier.as_str());
        let body = azul_appkit::l10n::translate_text(info, &said.clone().into());
        info.post_notification(
            azul::notification::Notification::create(format!("azdrive-tier-back-{tier}"), "AzDrive")
                .with_body(body),
        );
        s.info(said);
    }
    s.tier_news = Some(news);
}

/// "Notify me" for the closed tier `tier`.
pub(crate) fn wait_for_tier(s: &mut DriveState, tier: &str) {
    match Waitlist::new(s.period_tokens.dir()).add(tier) {
        Ok(()) => {
            println!("AZDRIVE_TIER_WAITLIST {tier}");
            s.info(Phrase::new("azdrive-tier-waitlisted").arg("tier", tier));
        }
        Err(why) => s.error(Phrase::new("azdrive-tier-not-waitlisted").arg("why", why.as_str())),
    }
}
