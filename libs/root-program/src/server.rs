//! The work behind the orders.

use azlin_orders::server::{Again, CarriedBy, Desk, NotAgain, Right, Work};
use serde::{Deserialize, Serialize};

use crate::Order;

pub struct Root;

/// What is done after old settings came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum After {}

impl Again for Root {
    type Again = After;

    fn again(&mut self, what: &After) -> Result<(), NotAgain> {
        match *what {}
    }
}

impl Work for Root {
    type Orders = Order;
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    /// No order brings a file yet.
    const FILE_MOST: u64 = 0;

    fn rights(order: &Order) -> &'static [Right] {
        match *order {}
    }

    fn carry_out(&mut self, order: Order, _desk: &mut Desk<'_, Root>) -> CarriedBy<Root> {
        match order {}
    }
}
