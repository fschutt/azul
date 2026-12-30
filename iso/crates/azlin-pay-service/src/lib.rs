//! The payments of a storage, as the server functions of a site.
//!
//! The site is a `.sdt` file like any other: `azproxy.json` in the folder `site`, and this program, built for
//! `wasm32-wasip1`, as `server/pay.wasm`. It runs behind azproxy, each call in a sandbox of its own.
//!
//! ```text
//!  a page or an app ──► pay.offers  pay.begin  pay.order  pay.change  pay.tokens  pay.redeem  pay.account  pay.credits
//!  a payment company ─► pay.heard.stripe  pay.heard.gocardless  …
//!  azctl pay deliver ─► pay.settle ─► pay.sign ─► the storage
//! ```
//!
//! What each function holds is a table in [`functions`]. The payments themselves are in `azlin_token`; here is only the way
//! from a call to them and back.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use azlin_fn::{Call, Failed, Refused, Wrong};
use azlin_token::heard::{Delivery, Taken};
use azlin_token::pay_asks::{is_now, Ask, For};
use azlin_token::settle::Desk;
use serde_json::{json, Value};

pub mod calls;
pub mod desk;
pub mod functions;
#[cfg(not(target_family = "wasm"))]
pub mod new_key;
pub mod settings;
pub mod sign;
pub mod web;

use calls::{said, text, Gives, Till};
use functions::{Company, Function};
use settings::Settings;
use web::at_once;

/// The answer to one call.
///
/// # Errors
///
/// [`Refused`] with a sentence for the visitor, or [`Failed`] with one for the log.
pub fn answer(call: &Call) -> Result<Value, Wrong> {
    let function = Function::of_code(&call.function).ok_or_else(|| call.no_such_function())?;
    let settings = Settings::of(call);
    let input = &call.input;
    let of_the_payments = |request| {
        let service = desk::service(&settings, function.part())?;
        said(&at_once(service.handle(request, desk::now().get()))?)
    };
    match function {
        Function::Offers => of_the_payments(calls::offers(input)?),
        Function::Begin => of_the_payments(calls::begin(input)?),
        Function::Order => of_the_payments(calls::see(input)?),
        Function::Change => of_the_payments(calls::change(input)?),
        Function::Tokens => of_the_payments(calls::tokens(input)),
        Function::Credits => of_the_payments(calls::credits(input)?),
        Function::Redeem => {
            let gives = match text(input, "gives")? {
                "voucher" => Gives::Voucher,
                _ => Gives::Token,
            };
            take(&settings, gives, text(input, "say")?)
        }
        Function::Account => {
            let say = json!({ "account": text(input, "account")? });
            take(&settings, Gives::Look, &say.to_string())
        }
        Function::Heard(company) => heard(&settings, company, call),
        Function::Settle => settle(&settings, text(input, "ask")?, text(input, "seal")?),
        Function::Sign => {
            let signed = sign::Keys::of(&settings)?.sign(text(input, "ask")?, desk::now())?;
            Ok(json!({ "answer": serde_json::to_string(&signed)? }))
        }
    }
}

fn take(settings: &Settings, gives: Gives, say: &str) -> Result<Value, Wrong> {
    let till = Till {
        svc: &desk::service(settings, None)?,
        plans: &desk::plans(settings)?,
        owed: &desk::shared_key(settings, "OWED_KEY", For::Owed)?,
        now: desk::now(),
    };
    at_once(till.take(gives, say))?
}

/// Writes down what a payment company sent. Nobody looks into it here.
fn heard(settings: &Settings, company: Company, call: &Call) -> Result<Value, Wrong> {
    let hook = call.hook.as_ref().ok_or_else(|| {
        Failed(format!(
            "{} is a webhook: write hook in azproxy.json",
            call.name
        ))
    })?;
    let headers = company.headers().iter().filter_map(|name| {
        let value = hook.header(name)?;
        Some(((*name).to_string(), value.to_string()))
    });
    let delivery = Delivery::new(
        company.provider(),
        headers.collect(),
        hook.body.clone(),
        desk::now(),
    );
    Ok(match at_once(desk::inbox(settings)?.take(&delivery))?? {
        Taken::Waits => json!({ "status": 200, "body": "thanks" }),
        // The company sends it again later.
        Taken::Full => json!({ "status": 503, "body": "later, please" }),
    })
}

/// One step of `azctl pay deliver`.
fn settle(settings: &Settings, ask: &str, seal: &str) -> Result<Value, Wrong> {
    let no = || Refused("This is no question of the operator.".to_string());
    let operator = desk::shared_key(settings, "SETTLE_KEY", For::Settle)?;
    if !operator.fits(ask, seal) {
        return Err(no());
    }
    let ask: Ask = serde_json::from_str(ask).map_err(|_| no())?;
    if !is_now(ask.at, desk::now()) {
        return Err(Refused(
            "The clocks differ by more than five minutes.".to_string(),
        ));
    }
    let desk = Desk {
        svc: &desk::service(settings, Function::Settle.part())?,
        inbox: &desk::inbox(settings)?,
        plans: &desk::plans(settings)?,
        owed: &desk::shared_key(settings, "OWED_KEY", For::Owed)?,
        clock: &desk::now,
    };
    match at_once(desk.work(&ask.work))? {
        Ok(did) => Ok(json!({ "answer": serde_json::to_string(&did)? })),
        Err(refused) => Err(Failed(azlin_token::error_code(&refused))),
    }
}
