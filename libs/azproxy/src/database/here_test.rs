use azul_storage::testing::TempDir;

use super::*;
use crate::relay::{
    backend::{BackendKind, TlsMode},
    store::{relay_dir_for, save_config, RelayConfig},
};

const SITE: &str = "wp.example.org";

#[test]
fn a_server_says_what_a_site_is_bound_to_and_never_the_password() {
    let dir = TempDir::new("db-here");
    let store = Store::new(dir.path().join("r"));
    let answer = |host: &str| super::answer(store.root(), host).unwrap();
    assert_eq!(answer(SITE)["site"], false);
    store.ensure_site(SITE).unwrap();
    let first = answer(SITE);
    assert_eq!((&first["site"], &first["app"], &first["bound"], &first["damaged"]), (&json!(true), &json!(false), &Value::Null, &json!(false)));
    let folder = relay_dir_for(store.root(), SITE);
    let config = RelayConfig { site: SITE.to_string(), engine: BackendKind::MySql, address: Some("mysql://u@127.0.0.1:3306/d".to_string()), secret_name: "DB_PASSWORD".to_string(), tls: TlsMode::parse("link:vps1").unwrap(), ..RelayConfig::default() };
    save_config(&folder, &config).unwrap();
    crate::relay::store::secret_write(&store.root().join("secrets"), SITE, "DB_PASSWORD", b"hunter2hunter2").unwrap();
    let bound = answer(SITE);
    assert_eq!((&bound["bound"]["tls"], &bound["bound"]["address"], &bound["bound"]["lend"]), (&json!("link:vps1"), &json!("mysql://u@127.0.0.1:3306/d"), &json!(false)));
    assert!(!bound.to_string().contains("hunter2"));
    std::fs::write(folder.join("config.toml"), "nothing").unwrap();
    let damaged = answer(SITE);
    assert_eq!((&damaged["bound"], &damaged["damaged"]), (&Value::Null, &json!(true)));
    assert!(super::answer(store.root(), "../x").is_err());
}
