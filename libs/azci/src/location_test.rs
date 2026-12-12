use super::*;

const ADDRESS: &str = "https://store.example.test:8443/v1/blobs/sha384-abc";

#[test]
fn the_address_and_the_range_are_in_the_config_and_on_no_command_line() {
    let config = curl_config(ADDRESS, Some((10, 99))).unwrap();
    assert_eq!(config, format!("url = \"{ADDRESS}\"\nrange = \"10-99\"\n"));
    assert_eq!(curl_config(ADDRESS, None).unwrap(), format!("url = \"{ADDRESS}\"\n"));
    let command = curl_command(Path::new("/scratch/answer"));
    let args: Vec<String> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert!(args.windows(2).any(|pair| pair == ["--config", "-"]), "{args:?}");
    assert!(args.iter().all(|arg| !arg.contains("://") && !arg.contains("range")), "{args:?}");
}

#[test]
fn an_address_that_could_end_a_line_of_the_config_or_holds_a_password_is_refused() {
    for bad in [
        "https://store.example.test/a\nheader = \"X: y\"",
        "https://store.example.test/a b",
        "https://store.example.test/a\"b",
        "https://store.example.test/a\\b",
        "https://store.example.test/a\rb",
    ] {
        let why = curl_config(bad, None).unwrap_err();
        assert!(why.contains("no space, quote, backslash or control character"), "{why}");
    }
    let why = curl_config("https://user:secret@store.example.test/v1", None).unwrap_err();
    assert!(why.contains("no user name or password"), "{why}");
    assert!(!why.contains("secret") && !why.contains("store.example.test"), "{why}");
}

#[test]
fn a_message_names_a_file_of_the_store_and_not_its_address() {
    let said = "curl: (6) Could not resolve host: store.example.test";
    let text = hidden(said, ADDRESS);
    assert_eq!(text, "curl: (6) Could not resolve host: the tool store");
    let text = hidden("curl: (7) Failed to connect to store.example.test port 8443: refused", ADDRESS);
    assert!(!text.contains("store.example.test"), "{text}");
    let text = hidden(&format!("{ADDRESS} gave nothing"), ADDRESS);
    assert_eq!(text, "the tool store gave nothing");
    assert_eq!(file_of(ADDRESS), "sha384-abc");
    assert_eq!(file_of("https://store.example.test/"), "a file");
    // an address with no host or no port is no reason to cut a message to pieces
    assert_eq!(hidden("a text", "not an address"), "a text");
    assert_eq!(hidden("a text", "http://:80/x"), "a text");
}

#[test]
fn a_store_that_does_not_answer_is_named_without_its_address() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/azci-location-{}", std::process::id()));
    // nothing listens on port 1
    let why = fetch("http://127.0.0.1:1/v1/index.json", None, &folder).unwrap_err();
    assert!(why.starts_with("the tool store (index.json): "), "{why}");
    assert!(!why.contains("127.0.0.1") && !why.contains("/v1"), "{why}");
    let why = fetch("http://example.test/v1/index.json", None, &folder).unwrap_err();
    assert_eq!(why, "the address of a web store starts with https://");
}
