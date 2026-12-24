use super::*;
use crate::databases::read_address;

fn pasted(text: &str) -> Pasted {
    read_pasted(text).unwrap_or_else(|words| panic!("{text}: {words}"))
}

fn fields(connection: &Connection) -> [&str; 4] {
    [&connection.server, &connection.port, &connection.database, &connection.user]
}

fn key<T: std::fmt::Debug>(result: Outcome<T>) -> String {
    result.unwrap_err().key
}

#[test]
fn a_pasted_address_fills_every_field_and_its_password_is_apart() {
    let read = pasted(" mysql://shop:p%40ss%3Aword@db.example.net:3307/shop?ssl-mode=REQUIRED ");
    assert_eq!((read.connection.engine, fields(&read.connection)), (Engine::MySql, ["db.example.net", "3307", "shop", "shop"]));
    assert_eq!(read.secret.as_ref().map(Secret::expose), Some("p@ss:word"));
    assert_eq!(read.connection.address(), Ok("mysql://shop@db.example.net:3307/shop".to_string()));
    let read = pasted("mariadb://shop@[2001:db8::1]:3306/shop");
    assert_eq!((fields(&read.connection), read.secret), (["2001:db8::1", "3306", "shop", "shop"], None));
    assert_eq!(read.connection.address(), Ok("mysql://shop@[2001:db8::1]:3306/shop".to_string()));
    let read = pasted("libsql://notes-example.turso.io?authToken=abc.def");
    assert_eq!((read.connection.engine, fields(&read.connection)), (Engine::LibSql, ["notes-example.turso.io", "", "", ""]));
    assert_eq!(read.secret.as_ref().map(Secret::expose), Some("abc.def"));
    assert_eq!(read.connection.address(), Ok("libsql://notes-example.turso.io".to_string()));
}

#[test]
fn what_no_website_can_use_is_said_and_not_guessed() {
    assert_eq!(key(read_pasted("postgres://shop@db.example.net/shop")), "azworkspace-databases-no-postgres");
    for text in ["https://db.example.net", "db.example.net", "mysql://%zz@db.example.net/shop"] {
        assert_eq!(key(read_pasted(text)), "azworkspace-databases-address-invalid", "{text}");
    }
    // the field of the server holds it still, and the button says the same
    let typed = Connection { server: "postgres://shop@db.example.net/shop".to_string(), ..Connection::default() };
    assert_eq!(key(typed.address()), "azworkspace-databases-no-postgres");
}

#[test]
fn the_first_field_that_is_missing_or_wrong_is_named() {
    let full = Connection { server: "DB.example.net".to_string(), port: String::new(), database: "shop".to_string(), user: "shop owner".to_string(), engine: Engine::MySql };
    assert_eq!(full.address(), Ok("mysql://shop%20owner@db.example.net:3306/shop".to_string()));
    let cases = [
        (Connection { server: " ".to_string(), ..full.clone() }, "azworkspace-databases-server-empty"),
        (Connection { server: "db example".to_string(), ..full.clone() }, "azworkspace-databases-server-invalid"),
        (Connection { port: "70000".to_string(), ..full.clone() }, "azworkspace-databases-port-invalid"),
        (Connection { port: "0".to_string(), ..full.clone() }, "azworkspace-databases-port-invalid"),
        (Connection { database: String::new(), ..full.clone() }, "azworkspace-databases-database-empty"),
        (Connection { user: String::new(), ..full.clone() }, "azworkspace-databases-user-empty"),
    ];
    for (connection, words) in cases {
        assert_eq!(key(connection.address()), words);
    }
    // the port may stand behind the server, and the field of the port goes before it
    let behind = Connection { server: "db.example.net:3307".to_string(), ..full.clone() };
    assert_eq!(behind.address(), Ok("mysql://shop%20owner@db.example.net:3307/shop".to_string()));
    assert_eq!(Connection { port: "3308".to_string(), ..behind }.address(), Ok("mysql://shop%20owner@db.example.net:3308/shop".to_string()));
}

#[test]
fn the_model_keeps_the_address_as_it_is_and_the_list_gets_a_name() {
    let shop = pasted("mysql://sh%C3%B6p:x@db.example.net/shop").connection;
    let notes = pasted("libsql://notes-example.turso.io:8443").connection;
    for connection in [&shop, &notes] {
        let address = connection.address().unwrap();
        assert_eq!(read_address(&address, 2048), Ok((connection.engine, address)));
    }
    assert_eq!([shop.name(), notes.name(), Connection::default().name()], ["shop", "notes-example", "MySQL / MariaDB"]);
}
