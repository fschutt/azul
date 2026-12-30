//! What the storage costs, and what an account has paid for. Nobody signs in for either: whoever asks for the prices has no account yet, and
//! what was paid for is signed by the payment service, so it does not matter who brings it.

use azlin_cluster_map::prices::SignedPrices;
use azlin_regbase::Exporter;
use azlin_wire::{
    claimed::Claimed,
    ids::PricesNumber,
    limits::PRICES_MOST,
    verbs::{EntitlementPut, EntitlementTaken, PriceList, PriceTable, SignUp},
};
use bytes::Bytes;

use super::odd;
use crate::{
    chart::Seller,
    client::{unwritable, Client, Unanswered},
    fault::NotDone,
    link::Sending,
    nodes::Whom,
};

/// What an operator says about new customers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prices {
    /// Whether somebody new gets an account here, and how.
    pub sign_up: SignUp,
    /// The signed lists with their number. `None`: this storage sells nothing. No signature is checked here:
    /// [`Signers`](azlin_cluster_map::prices::Signers) does that, by what the app knows about the seller.
    pub lists: Option<(PricesNumber, SignedPrices)>,
}

impl Client {
    /// Whose prices count here, how somebody gets an account, and where a person pays: by the newest signed map that this device has, and never by the
    /// answer of a server. Whoever opens an account gets no map before that. For him it goes by the signed list of the seeds, from the moment on when
    /// he has accepted the storage ([`first`](crate::first)).
    ///
    /// It asks nobody. `None`: this device has neither of the two yet.
    ///
    /// Example: Anna presses "More room". Her app shows "You pay at pay.example.com" and opens that site. Somebody who has broken into one server
    /// cannot send her to a site of his own.
    #[must_use]
    pub fn seller(&self) -> Option<Seller> {
        self.chart.seller()
    }

    /// Brings what the payment service has signed for an account: the seats, the bytes, and until when. `paper` is an entitlement of
    /// `azlin_creds`.
    ///
    /// The app of somebody who has just paid calls it, and the program of the operator that delivers what the apps did not. The same paper
    /// can be sent any number of times.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused: the paper is not signed by the payment service of this storage.
    pub async fn entitlement_put(
        &self,
        paper: Vec<u8>,
    ) -> Result<Claimed<EntitlementTaken>, NotDone> {
        let bytes = paper.len() as u64;
        let sending = Sending::new(EntitlementPut {}, Bytes::from(paper));
        let sending = sending.ok_or_else(unwritable)?;
        let write = move |_: &Exporter| Ok(sending.clone());
        self.until_stopped(Box::pin(async {
            let answer = self.ask_as_stranger(write, bytes, Whom::Leader).await;
            let said = answer.map_err(Unanswered::into_not_done)?.said;
            Ok(Claimed::of(said.to_ask_next().outcome))
        }))
        .await
    }

    /// Asks what the storage costs, and whether it takes new customers.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or what it sent are no prices.
    pub async fn price_list(&self) -> Result<Claimed<Prices>, NotDone> {
        let sending = Sending::new(PriceList {}, Bytes::new()).ok_or_else(unwritable)?;
        let write = move |_: &Exporter| Ok(sending.clone());
        self.until_stopped(Box::pin(async {
            let answer = self
                .ask_as_stranger(write, PRICES_MOST, Whom::Anybody)
                .await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            let said = answer.said.to_check();
            let lists = match said.list {
                PriceTable::None => None,
                PriceTable::Signed { number } => {
                    let lists = SignedPrices::from_bytes(&answer.body).map_err(odd)?;
                    Some((number, lists))
                }
            };
            Ok(Claimed::of(Prices {
                sign_up: said.sign_up,
                lists,
            }))
        }))
        .await
    }
}
