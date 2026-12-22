use super::*;

fn me(name: &str) -> Announcement {
    Announcement { program: "azproxy".to_string(), name: name.to_string(), ssh_port: 22, port: 8080, version: "0.1.0".to_string() }
}

#[test]
fn what_discover_found_is_printed_as_lines_with_the_next_command_and_as_json() {
    assert_eq!(found_text(&[], 3), "nobody answered in 3 seconds\nNext: on the other machine run: azproxy announce\n");
    let found = vec![Found { address: "192.168.1.20".parse().unwrap(), announcement: me("pi") }, Found { address: "10.0.0.5".parse().unwrap(), announcement: Announcement { port: 0, ssh_port: 2222, ..me("studio") } }];
    let text = found_text(&found, 3);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "pi               192.168.1.20     ssh 22  proxy on port 8080  azproxy 0.1.0");
    assert_eq!(lines[1], "studio           10.0.0.5         ssh 2222  azproxy 0.1.0");
    assert_eq!(lines[2], "Next: azproxy install --ssh USER@pi --lan");
    let json = found_json(&found, 3);
    assert_eq!((json["seconds"].as_u64(), json["found"][0]["name"].as_str(), json["found"][0]["address"].as_str(), json["found"][1]["ssh_port"].as_u64()), (Some(3), Some("pi"), Some("192.168.1.20"), Some(2222)));
}

#[test]
fn a_refusal_keeps_its_exit_code_and_its_name() {
    let exits: Vec<(i32, String)> = [LanError::InUse("0.0.0.0:47317".parse().unwrap()), LanError::NotPlain("../x".to_string()), LanError::NotSent("no network".to_string())]
        .into_iter()
        .map(|error| failure(error))
        .map(|failure| (failure.exit, failure.code))
        .collect();
    assert_eq!(exits[0], (2, "lan-port-taken".to_string()));
    assert_eq!(exits[1].0, 64);
    assert_eq!(exits[2], (1, "lan-send".to_string()));
}
