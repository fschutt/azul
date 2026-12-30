//! The site that takes the money for a storage: `pay.example.com`, an azproxy with the functions of `azlin-pay-service`.
//!
//! The payments behind it are the ones a token server has, with the same questions and answers. Only the way there is another one:
//!
//! ```text
//! a token server   GET /v1/checkout/ck_7
//! this site        POST /_azl/fn/pay.order   {"order": "ck_7"}
//!                  {"status": 200, "answer": "{\"status\":\"approved\", ...}"}
//! ```
//!
//! [`Site`] is that translation, as a [`Transport`]. So [`TokenServer`] places an order here, asks how it stands and has its months
//! signed without a line that knows of the difference. A question that the site has no function for is refused on this computer.
//!
//! The second half are the four questions about an account, which a token server does not have. An account is a number, and it stands in
//! none of the questions about an order. In the same way nothing of an order stands in the questions here: the site must not learn who
//! has paid for which account.

use azlin_contract::{PriceLadder, RedeemAnswer, RedeemRefusal, CLIENT_HEADER};
use serde::Deserialize;

use super::*;

/// Where the functions of a site are.
const FUNCTIONS: &str = "/_azl/fn/";

/// Beside the answer of the payments the site sends the paper that the storage does not have yet. It travels from [`Site`] to its
/// reader as a header of this name.
const PAPER: &str = "x-paper";

/// The site at `host`, asked through `http`.
pub struct Site<'a> {
    base: String,
    http: &'a dyn Transport,
}

/// A function of the site and what it gets.
struct Asked<'c> {
    function: &'c str,
    input: Value,
}

/// What a function answers.
#[derive(Deserialize)]
struct Said {
    /// Of the payments. `pay.sign` has none: when it does not sign, the site itself says no.
    #[serde(default = "well")]
    status: u16,
    answer: String,
    #[serde(default)]
    paper: Option<String>,
}

const fn well() -> u16 {
    200
}

impl<'a> Site<'a> {
    /// `host` is the name out of the signed map of the storage, and never one that a server or a line names: whoever can change it takes
    /// the money. It is asked over https at the usual port.
    ///
    /// # Errors
    ///
    /// [`TokenError::Config`]: `host` is no name of a host, or `http` does not send there ([`azul_storage::trust::admits`]).
    pub fn new(host: &str, http: &'a dyn Transport) -> Result<Site<'a>, TokenError> {
        let base = format!("https://{host}");
        if url_host(&base) != Some((host, true)) {
            return Err(TokenError::Config(format!(
                "{host:?} is no name of a site."
            )));
        }
        azul_storage::trust::admits(http.trust_class(), &base, azul_storage::trust::test_build())
            .map_err(TokenError::Config)?;
        Ok(Site { base, http })
    }

    /// Which function answers `call`. `None`: the site has none.
    fn asked<'c>(&self, call: &'c HttpCall) -> Option<Asked<'c>> {
        let rest = call.url.strip_prefix(&self.base)?;
        if let Some(function) = rest.strip_prefix(FUNCTIONS) {
            // A question about an account. It goes without the version of the app: that would make it easier to match with an order.
            let input = serde_json::from_slice(&call.body).ok()?;
            return Some(Asked { function, input });
        }
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let say = || String::from_utf8_lossy(&call.body).into_owned();
        let once = header(call, IDEMPOTENCY_HEADER);
        let steps: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let (function, mut input) = match (call.method, steps.as_slice()) {
            (Method::Get, ["v1", "checkout", "options"]) => ("pay.offers", json!({ "say": query })),
            (Method::Post, ["v1", "checkout"]) => {
                ("pay.begin", json!({ "say": say(), "once": once }))
            }
            (Method::Get, ["v1", "checkout", order]) => ("pay.order", json!({ "order": order })),
            (Method::Post, ["v1", "checkout", order, act]) => (
                "pay.change",
                json!({ "order": order, "act": act, "say": say() }),
            ),
            (Method::Get, ["v1", "tokens", "keys"]) => ("pay.tokens", json!({})),
            (Method::Post, ["v1", "tokens", "issue"]) => ("pay.tokens", json!({ "say": say() })),
            _ => return None,
        };
        if once.is_none() {
            input.as_object_mut()?.remove("once");
        }
        if let Some(client) = header(call, CLIENT_HEADER) {
            input["client"] = json!(client);
        }
        Some(Asked { function, input })
    }
}

fn header<'c>(call: &'c HttpCall, name: &str) -> Option<&'c str> {
    let mut headers = call.headers.iter();
    let found = headers.find(|(have, _)| have.eq_ignore_ascii_case(name));
    found.map(|(_, value)| value.as_str())
}

impl Transport for Site<'_> {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let Asked { function, input } = self
            .asked(call)
            .ok_or_else(|| String::from("the site that takes the payment has no such function"))?;
        let reply = self.http.send(&HttpCall {
            method: Method::Post,
            url: format!("{}{FUNCTIONS}{function}", self.base),
            headers: vec![
                (String::from("accept"), String::from("application/json")),
                // A function answers the pages of its own site, and whoever says the same.
                (String::from("origin"), self.base.clone()),
            ],
            body: input.to_string().into_bytes(),
            content_type: String::from("application/json"),
            limits: call.limits,
        })?;
        if !reply.is_success() {
            // The site itself says no, in the words of a token server: too many questions, or it does not answer now.
            return Ok(reply);
        }
        let said: Said = serde_json::from_slice(&reply.body)
            .map_err(|_| String::from("the site that takes the payment answered something else"))?;
        Ok(HttpReply {
            status: said.status,
            headers: said
                .paper
                .map(|paper| (PAPER.to_string(), paper))
                .into_iter()
                .collect(),
            body: said.answer.into_bytes(),
        })
    }

    fn trust_class(&self) -> azul_storage::trust::TrustClass {
        self.http.trust_class()
    }
}

/// What an account has at the site.
#[derive(Clone, PartialEq, Eq)]
pub struct AccountHas {
    /// Until when it is paid, in seconds since 1970.
    pub until: u64,
    /// `1TB`.
    pub tier: Option<String>,
    /// How many days of the plan before were counted in the new one.
    pub credited_days: Option<u32>,
    /// The entitlement that the storage does not have yet, for [`TokenServer::signed_paper`].
    pub paper: Option<String>,
}

impl fmt::Debug for AccountHas {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountHas")
            .field("until", &self.until)
            .field("tier", &self.tier)
            .field("credited_days", &self.credited_days)
            .field("paper", &self.paper.is_some())
            .finish()
    }
}

impl AccountHas {
    fn of(reply: &HttpReply) -> Result<AccountHas, TokenError> {
        let answer: RedeemAnswer = serde_json::from_slice(&reply.body)
            .map_err(|e| odd(&format!("what the account has does not read: {e}")))?;
        Ok(AccountHas {
            until: u64::try_from(answer.period_until.unix())
                .map_err(|_| odd("the account is paid until a day before 1970"))?,
            tier: answer.tier,
            credited_days: answer.credited_days,
            paper: reply.header(PAPER).map(str::to_string),
        })
    }
}

fn odd(why: &str) -> TokenError {
    TokenError::Protocol(why.to_string())
}

impl<'a> TokenServer<'a> {
    /// The payments behind `site`. Nobody signs in there, so no token of a drive is ever sent.
    #[must_use]
    pub fn of_site(site: &'a Site<'a>) -> TokenServer<'a> {
        TokenServer {
            base: site.base.clone(),
            transport: site,
            policy: Policy::TOKEN,
            sleep: Arc::new(std::thread::sleep) as Sleep,
            outbox: None,
            operator: None,
            language: String::new(),
            signers: None,
        }
    }

    /// The ways to pay for `query`, as the text that azlin-pay reads. Every amount in it is one of `ladder`, whose signature the
    /// caller has checked.
    ///
    /// # Errors
    ///
    /// No answer, a refusal, or a price that is not the signed one.
    pub fn offers(
        &self,
        query: &OptionsQuery<'_>,
        ladder: &PriceLadder,
    ) -> Result<String, TokenError> {
        let options = self.unchecked_options(query)?;
        crate::prices::check_options(&options, ladder, query.tier.trim(), query.months)?;
        Ok(options.to_string())
    }

    fn ask(&self, function: &str, input: &Value) -> Result<HttpReply, TokenError> {
        self.exchange(
            Method::Post,
            &format!("{FUNCTIONS}{function}"),
            None,
            Some(input),
        )
    }

    /// Gives the month of `token` to `account`. With `change` the account moves to the plan of the token, and the days that are left of the
    /// old plan are counted in the new one; without it the month becomes days of the plan that the account has.
    ///
    /// The same token again for the same account is answered again, so after a lost answer the same call is made once more.
    ///
    /// # Errors
    ///
    /// No answer, or a refusal that is not about the token.
    pub fn give_month(
        &self,
        account: &str,
        token: &PeriodToken,
        change: bool,
    ) -> Result<Result<AccountHas, RedeemRefusal>, TokenError> {
        let mut say = json!({
            "account": account,
            "tier": token.tier,
            "year": token.year,
            "nonce": token.nonce,
            "signature": token.signature,
            "randomizer": token.randomizer,
        });
        if change {
            say["change_tier"] = json!(true);
        }
        let reply = self.ask(
            "pay.redeem",
            &json!({ "gives": "token", "say": say.to_string() }),
        )?;
        if reply.is_success() {
            return AccountHas::of(&reply).map(Ok);
        }
        match serde_json::from_slice::<RedeemRefusal>(&reply.body) {
            Ok(RedeemRefusal::Unknown) | Err(_) => Err(refusal(&reply, false)),
            Ok(refused) => Ok(Err(refused)),
        }
    }

    /// Gives what the voucher `code` is worth to `account`. The same code again for the same account is answered again.
    ///
    /// # Errors
    ///
    /// No answer, or the voucher is not valid.
    pub fn give_voucher(&self, account: &str, code: &str) -> Result<AccountHas, TokenError> {
        let say = json!({ "account": account, "code": code.trim() });
        let reply = self.ask(
            "pay.redeem",
            &json!({ "gives": "voucher", "say": say.to_string() }),
        )?;
        if reply.is_success() {
            AccountHas::of(&reply)
        } else {
            Err(refusal(&reply, false))
        }
    }

    /// What `account` has. `None`: nobody has ever paid for it here.
    ///
    /// # Errors
    ///
    /// No answer, or another refusal.
    pub fn account_has(&self, account: &str) -> Result<Option<AccountHas>, TokenError> {
        let reply = self.ask("pay.account", &json!({ "account": account }))?;
        if reply.is_success() {
            return AccountHas::of(&reply).map(Some);
        }
        let refused = refusal(&reply, false);
        if refused.is_no_such_account() {
            Ok(None)
        } else {
            Err(refused)
        }
    }

    /// The bytes of the entitlement that `paper` is, signed with the payments key. The storage takes them from anybody.
    ///
    /// # Errors
    ///
    /// No answer, or the site did not seal this paper.
    pub fn signed_paper(&self, paper: &str) -> Result<Vec<u8>, TokenError> {
        use base64::{engine::general_purpose::STANDARD, Engine as _};

        #[derive(Deserialize)]
        struct Signed {
            papers: Vec<String>,
        }
        let paper: Value = serde_json::from_str(paper)
            .map_err(|_| odd("the paper for the storage does not read"))?;
        let ask = json!({ "sign": "owed", "papers": [paper] });
        let reply = self.ask("pay.sign", &json!({ "ask": ask.to_string() }))?;
        if !reply.is_success() {
            return Err(refusal(&reply, false));
        }
        let signed: Signed = serde_json::from_slice(&reply.body)
            .map_err(|_| odd("the signed paper for the storage does not read"))?;
        let [paper] = signed.papers.as_slice() else {
            return Err(odd(
                "one paper was sent to be signed, and another number came back",
            ));
        };
        STANDARD
            .decode(paper)
            .map_err(|_| odd("the signed paper for the storage does not read"))
    }
}

#[cfg(test)]
#[path = "site_test.rs"]
mod tests;
