//! Withdrawing from an order in its first days: the two questions the app asks the token server, and which orders of a
//! drive there are to ask about.
//!
//! The rule, the days and the messages are the contract's ([`azlin_contract::WithdrawalView`]). The app proves an order
//! with its issue key, which the drive's vaults keep ([`orders_of`]); an order that is not paid yet has none, there its id
//! is the proof. The answer to a declaration is its confirmation: ask again and the same one comes, so an app that ended
//! before it saved the confirmation gets it later.

use azlin_contract::{WithdrawalReceipt, WithdrawalRequest, WithdrawalView, WITHDRAWAL_CODE_PREFIX};
use azul_crypto::compat::sha256;

use super::*;
use crate::vault::VaultState;

/// One order of a drive that its buyer could withdraw from.
#[derive(Clone, PartialEq, Eq)]
pub struct OrderKey {
    pub checkout_id: String,
    pub issue_key: String,
}

impl fmt::Debug for OrderKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrderKey").field("checkout_id", &self.checkout_id).finish_non_exhaustive()
    }
}

impl OrderKey {
    /// The code its receipt carries for the page `pay.azlin.io/withdraw`, for the day the app is gone. It can withdraw from
    /// this order and nothing else: the issue key is not in it. The token server makes the same one (azlin-token's
    /// `withdrawal::code_for`; both tests hold the same example). `None` for an id of another form.
    #[must_use]
    pub fn withdrawal_code(&self) -> Option<String> {
        let id = crate::cash::id_bytes(self.checkout_id.trim())?;
        let hash = crate::period::hex(&sha256(format!("azlin issue key v1:{}", self.issue_key.trim()).as_bytes()));
        let said = [b"azlin withdrawal code v1:".as_slice(), hash.as_bytes(), &id].concat();
        let mut bytes = id.to_vec();
        bytes.extend_from_slice(&sha256(&said)[..CODE_CHECK]);
        Some(crate::cash::code_text(WITHDRAWAL_CODE_PREFIX, &bytes))
    }
}

/// The bytes of a withdrawal code that prove it.
const CODE_CHECK: usize = 10;

/// The orders `state` knows, each once: those that are kept for their price, and those that still bring months.
/// Which of them can be withdrawn the token server says ([`TokenServer::withdrawal`]).
#[must_use]
pub fn orders_of(state: &VaultState) -> Vec<OrderKey> {
    let kept = state.locks.iter().map(|lock| (&lock.checkout_id, &lock.issue_key));
    let bringing = state.grants.iter().map(|grant| (&grant.checkout_id, &grant.issue_key));
    let mut orders: Vec<OrderKey> = Vec::new();
    for (checkout_id, issue_key) in kept.chain(bringing) {
        if orders.iter().all(|order| order.checkout_id != *checkout_id) {
            orders.push(OrderKey { checkout_id: checkout_id.clone(), issue_key: issue_key.clone() });
        }
    }
    orders
}

impl TokenServer<'_> {
    /// The order `checkout_id` as its withdrawal page shows it: until when, what goes back, the withdrawal when it was
    /// declared. Changes nothing. `issue_key`: none for an order that is not paid yet.
    ///
    /// # Errors
    ///
    /// No answer, `issue_key_wrong`, `no_such_checkout`, or an answer that does not read as one.
    pub fn withdrawal(&self, checkout_id: &str, issue_key: Option<&str>) -> Result<WithdrawalView, TokenError> {
        self.about_withdrawal(checkout_id, "withdrawal", json!({ "issue_key": key_of(issue_key)? }))
    }

    /// Withdraws from the order `checkout_id`. The answer holds the confirmation, always
    /// ([`WithdrawalView::withdrawn`] is there); declared twice it is the first one.
    ///
    /// # Errors
    ///
    /// No answer (ask again: nothing is declared twice), `withdrawal_over`, `name_required`, `issue_key_wrong`,
    /// `no_such_checkout`, or an answer without a confirmation.
    pub fn withdraw(
        &self,
        checkout_id: &str,
        issue_key: Option<&str>,
        name: Option<&str>,
    ) -> Result<(WithdrawalView, WithdrawalReceipt), TokenError> {
        let request = WithdrawalRequest {
            issue_key: key_of(issue_key)?.unwrap_or_default(),
            name: name.and_then(azlin_contract::withdrawal_name),
        };
        let body = serde_json::to_value(&request).map_err(|e| TokenError::Protocol(e.to_string()))?;
        let view = self.about_withdrawal(checkout_id, "withdraw", body)?;
        let receipt = view.withdrawn.clone().ok_or_else(|| {
            TokenError::Protocol(String::from("the withdrawal's answer holds no confirmation"))
        })?;
        Ok((view, receipt))
    }

    fn about_withdrawal(&self, checkout_id: &str, what: &str, body: Value) -> Result<WithdrawalView, TokenError> {
        let id = check_id(checkout_id.trim())?;
        let path = format!("/v1/checkout/{id}/{what}");
        let value = self.call_or_null(Method::Post, &path, None, Some(&body))?;
        let view: WithdrawalView = serde_json::from_value(value)
            .map_err(|e| TokenError::Protocol(format!("the withdrawal's answer does not read as one: {e}")))?;
        if view.checkout_id.as_str() != id {
            return Err(TokenError::Protocol(String::from("the withdrawal's answer is about another order")));
        }
        Ok(view)
    }
}

/// An issue key as it is sent; refused when it cannot be one.
fn key_of(issue_key: Option<&str>) -> Result<Option<String>, TokenError> {
    let Some(key) = issue_key.map(str::trim) else {
        return Ok(None);
    };
    if key.is_empty() || key.len() > MAX_ISSUE_KEY {
        return Err(TokenError::Config(String::from("this is no issue key")));
    }
    Ok(Some(key.to_string()))
}
