//! The credits' list of cases (`azlin_credits::testlist`) against this server: its router, its SQL on
//! a real SQLite, its provider adapter and its webhooks. The payment sandbox's stand-in runs the
//! same list in azul.

use azlin_credits::testlist;

use crate::credits_world::Server;

#[test]
fn the_token_server_answers_the_list_the_stand_in_answers() {
    testlist::run(&|config| Box::new(Server::new(config)));
}
