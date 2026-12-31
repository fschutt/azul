//! The code of a new computer as squares, one after the other at the same place.
//!
//! The public keys of a computer have more than 4,000 bytes, and a square that a camera reads from the hand holds 320 letters. So there are about 18
//! squares, and a camera reads one of them at a time. Side by side they would fill the screen, and the person would go over all of them with her
//! phone. Here each one stands for a moment, and she holds the phone still: a round takes some eleven seconds, and what the phone has missed comes again.

use std::time::{SystemTime, UNIX_EPOCH};

use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    prelude::*,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};
use azul_appkit::{qr::QrCode, shell::is_phone, ui::qr_dom};

use crate::{camera::Lens, storage_page::Then, DriveState, Popup};

/// How long each one stands there, ms. The other device looks every 250 ms ([`EVERY_MS`](azlin_qr_read::frame::EVERY_MS)), so it sees each one
/// twice.
const EACH_MS: u64 = 600;
const _: () = assert!(EACH_MS >= 2 * azlin_qr_read::frame::EVERY_MS);

/// A point of a square, px. A phone is not as wide as that takes.
const POINT_PX: usize = 5;
const POINT_PX_PHONE: usize = 4;

const KEY: AzString = AzString::from_const_str("__azdrive_code_squares");

/// The white points on each side of a square ([`qr_dom`]).
const QUIET: usize = 4;

/// The size of a point on this device, px.
fn point_px() -> usize {
    if is_phone() {
        POINT_PX_PHONE
    } else {
        POINT_PX
    }
}

/// The one square of a line.
pub(crate) fn one(line: &str) -> Dom {
    let Ok(symbol) = QrCode::encode(line.as_bytes()) else {
        // The line itself stands below it.
        return Dom::create_div();
    };
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; margin-top: 8px;")
        .with_child(qr_dom(&symbol, point_px()))
}

/// Which of `of` squares stands there at `now` (ms of any clock), from 0.
fn stands_there(of: usize, now: u64) -> usize {
    let of = u64::try_from(of).unwrap_or(u64::MAX).max(1);
    usize::try_from(now / EACH_MS % of).unwrap_or(0)
}

/// The time on the wall, ms. When somebody sets it, another square stands there, and no harm is done.
fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0))
}

/// The squares of `code`, one for each line of it, in turn.
pub(crate) fn in_turn(code: &str, app: &RefAny) -> Dom {
    let lines: Vec<&str> = code.lines().collect();
    let at = stands_there(lines.len(), now());
    let point = point_px();
    let drawn = |line: Option<&&str>| line.and_then(|line| QrCode::encode(line.as_bytes()).ok());
    // The last one is smaller than the others. The words below it stay where they are.
    let side = drawn(lines.first()).map_or(0, |symbol| (symbol.size() + 2 * QUIET) * point);
    let mut place = Dom::create_div().with_css(format!(
        "display: flex; align-items: center; justify-content: center; width: {side}px; height: {side}px; flex-shrink: 0; background: #ffffff;"
    ));
    if let Some(symbol) = drawn(lines.get(at)) {
        place.add_child(qr_dom(&symbol, point));
    }
    let number = Dom::create_span_with_text(AzString::from(format!("{} / {}", at + 1, lines.len())));
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; align-items: center; margin-top: 8px;")
        .with_child(place)
        .with_child(number.with_css("font-size: 12px; opacity: 0.75; margin-top: 4px;"))
        // The camera takes their place and gives it back. With a key of their own they are a new part of the page then, so `on_shown` is called.
        .with_key(KEY)
        .with_callback(EventFilter::Component(ComponentEventFilter::AfterMount), app.clone(), on_shown)
}

/// The squares are on the page: from now on they take turns. The timer ends with them.
extern "C" fn on_shown(data: RefAny, mut info: CallbackInfo) -> Update {
    let get_time = info.get_system_time_fn();
    let every = Duration::System(SystemTimeDiff::from_millis(EACH_MS));
    info.add_timer(TimerId::unique(), Timer::create(data, on_turn, get_time).with_interval(every));
    Update::DoNothing
}

/// What the page is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turns {
    GoOn,
    /// The person writes into the field below, and the page stays as it is.
    Rest,
    /// The squares are gone.
    End,
}

impl Turns {
    fn of(then: &Then, lens: &Lens) -> Turns {
        match (then, lens) {
            (Then::Joining { line, .. }, Lens::Off | Lens::Refused) if line.is_empty() => Turns::GoOn,
            (Then::Joining { .. }, Lens::Off | Lens::Refused) => Turns::Rest,
            // The camera has their place.
            (Then::Joining { .. }, Lens::On(_)) => Turns::End,
            (Then::Picking | Then::Ask | Then::Naming { .. } | Then::Paper { .. } | Then::Paying(_), _) => Turns::End,
        }
    }
}

extern "C" fn on_turn(mut data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(s) = data.downcast_ref::<DriveState>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let turns = match s.popup.as_ref() {
        Some(Popup::AddDrive(d)) => Turns::of(&d.storage.then, &d.storage.lens),
        _ => Turns::End,
    };
    match turns {
        Turns::GoOn => TimerCallbackReturn::continue_and_refresh_dom(),
        Turns::Rest => TimerCallbackReturn::continue_unchanged(),
        Turns::End => TimerCallbackReturn::terminate_unchanged(),
    }
}

#[cfg(test)]
#[path = "code_squares_test.rs"]
mod code_squares_test;
