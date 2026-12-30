use super::*;

/// Somebody started the server by hand, with nothing above it, and moved it to another network: the last line says why it ended and how it goes on.
#[test]
fn a_server_that_ends_after_a_move_names_the_command_that_goes_on() {
    let command = crate::help::find("serve").unwrap();
    let parsed = crate::args::parse(command, &["--root", "./state", "--port", "8080"].map(str::to_string)).unwrap();
    let moved = Failure::new(exit::TRY_LATER, "restart", "this server was moved");
    let said = with_the_command(moved, &parsed);
    assert_eq!((said.exit, said.message.as_str()), (exit::TRY_LATER, "this server was moved. If nothing does: azproxy serve --root ./state --port 8080"));
}
