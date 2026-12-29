use super::*;

fn values(list: &[(&str, &str)]) -> Values {
    list.iter().map(|(name, value)| ((*name).to_string(), Zeroizing::new((*value).to_string()))).collect()
}

fn hosts(list: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
    list.iter().map(|(name, hosts)| ((*name).to_string(), hosts.iter().map(|host| (*host).to_string()).collect())).collect()
}

fn header(name: &str, value: &str) -> Vec<(String, String)> {
    vec![(name.to_string(), value.to_string())]
}

static TOKEN: &str = concat!("npm_", "Abcdefghij0123456789KLMNOPQRSTUVWXYZ");
static KEY: &str = "-----BEGIN KEY-----\nQUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=\nYWJjZGVmZ2hpamtsbW5vcHFyc3R1dnd4eXo=\n-----END KEY-----\n";

#[test]
fn a_stand_in_has_the_shape_of_the_value_and_nothing_of_it() {
    let shape = |text: &str| text.chars().map(|c| if c.is_ascii_lowercase() { 'a' } else if c.is_ascii_uppercase() { 'A' } else if c.is_ascii_digit() { '0' } else { c }).collect::<String>();
    for value in [TOKEN, concat!("ghp_", "0123456789abcdefghijABCDEFGHIJ012345"), "a1b2-c3d4-e5f6-a7b8-c9d0", KEY] {
        let made = stand_in(value).unwrap();
        assert_eq!(shape(&made), shape(value), "{value}");
        assert!(made != value && stand_in(value).unwrap() != made, "a new one for each run");
    }
    assert!(stand_in(TOKEN).unwrap().starts_with("npm_"), "a program knows the kind of a token by its beginning");
    assert!(!stand_in("\u{43f}\u{430}\u{440}\u{43e}\u{43b}\u{44c} 1").unwrap().contains(|c: char| c.is_alphanumeric() && !c.is_ascii()), "no letter of any alphabet stays");
    let short = stand_in("felix").unwrap();
    assert!(short.len() == 5 + 16 - 5 && !short.contains("felix"), "{short}");
    let hook = stand_in("https://user:pw@hooks.example.com/services/T0AB/B1CD/abcdefghijkl").unwrap();
    let rest = hook.strip_prefix("https://").unwrap();
    assert!(rest.split('@').nth(1).unwrap().starts_with("hooks.example.com/") && !hook.contains("services") && !hook.contains("user"), "{hook}");
}

#[test]
fn a_secret_goes_into_a_header_for_its_hosts_and_nowhere_else() {
    let (vault, job) = Vault::new(&values(&[("NPM_TOKEN", TOKEN), ("USER_NAME", "felix")]), &hosts(&[("NPM_TOKEN", &["registry.npmjs.org"]), ("USER_NAME", &["registry.npmjs.org"])]), BTreeSet::new()).unwrap();
    let (token, user) = (job["NPM_TOKEN"].to_string(), job["USER_NAME"].to_string());
    assert!(!token.contains("Abcdefghij") && !vault.searches());
    let out = vault.outgoing("registry.npmjs.org", "/x?y=1", &header("Authorization", &format!("Bearer {token}"))).unwrap();
    assert_eq!(out, Outgoing { target: "/x?y=1".to_string(), headers: header("Authorization", &format!("Bearer {TOKEN}")), used: vec!["NPM_TOKEN".to_string()] });
    let basic = format!("Basic {}", base64_encode(format!("{user}:{token}").as_bytes()));
    let out = vault.outgoing("registry.npmjs.org", "/", &header("authorization", &basic)).unwrap();
    assert_eq!(out.headers, header("authorization", &format!("Basic {}", base64_encode(format!("felix:{TOKEN}").as_bytes()))));
    assert_eq!(out.used, ["NPM_TOKEN", "USER_NAME"]);

    let encoded = base64_encode(format!("xx{token}").as_bytes());
    for (host, target, headers) in [
        ("evil.example", "/".to_string(), header("Authorization", &format!("Bearer {token}"))),
        ("sub.registry.npmjs.org", "/".to_string(), header("Authorization", &format!("Bearer {token}"))),
        ("evil.example", "/".to_string(), header("Authorization", &basic)),
        ("evil.example", format!("/?q={token}"), Vec::new()),
        ("evil.example", format!("/{}", crate::github_api::encoded(&base64_encode(token.as_bytes()))), Vec::new()),
        ("registry.npmjs.org", format!("/?q={token}"), Vec::new()),
        ("registry.npmjs.org", "/".to_string(), header("User-Agent", &token)),
        ("registry.npmjs.org", "/".to_string(), header("Idempotency-Key", &token)),
        ("registry.npmjs.org", "/".to_string(), header("x-amz-meta-token", &token)),
        ("registry.npmjs.org", "/".to_string(), header(&format!("X-{}", azul_crypto::vectors::encode_hex(token.as_bytes())), "1")),
        ("registry.npmjs.org", "/".to_string(), header("X-Api-Key", &encoded)),
        ("registry.npmjs.org", "/".to_string(), header("X-Api-Key", &azul_crypto::vectors::encode_hex(token.as_bytes()))),
        // the value itself, which the job never had
        ("registry.npmjs.org", "/".to_string(), header("Authorization", &format!("Bearer {TOKEN}"))),
    ] {
        let stop = vault.outgoing(host, &target, &headers).unwrap_err();
        assert_eq!(stop.secret, "NPM_TOKEN", "{host} {target} {headers:?}");
        assert!(!stop.why.contains(&token) && !stop.why.contains(TOKEN), "{}", stop.why);
    }
    assert!(vault.outgoing("evil.example", "/", &header("Authorization", "Bearer of-somebody-else")).is_ok());
}

#[test]
fn a_header_with_one_allowed_secret_does_not_carry_another_one_along() {
    let (vault, job) = Vault::new(&values(&[("A", TOKEN), ("B", "bbbbBBBB1111222233334444")]), &hosts(&[("A", &["a.example"]), ("B", &["b.example"])]), BTreeSet::new()).unwrap();
    let both = format!("Bearer {} {}", *job["A"], *job["B"]);
    assert_eq!(vault.outgoing("a.example", "/", &header("Authorization", &both)).unwrap_err().secret, "B");
    let hidden = format!("Bearer {} {}", *job["A"], base64_encode(job["B"].as_bytes()));
    assert_eq!(vault.outgoing("a.example", "/", &header("Authorization", &hidden)).unwrap_err().secret, "B");
}

#[test]
fn an_address_that_is_a_secret_reaches_its_own_host_only() {
    let hook = "https://hooks.example.com/services/T0AB/B1CD/abcdefghijkl0123";
    let (vault, job) = Vault::new(&values(&[("HOOK", hook)]), &hosts(&[("HOOK", &["hooks.example.com", "other.example.com"])]), BTreeSet::new()).unwrap();
    let path = job["HOOK"].strip_prefix("https://hooks.example.com").unwrap().to_string();
    let out = vault.outgoing("hooks.example.com", &path, &[]).unwrap();
    assert_eq!((out.target.as_str(), &out.used[..]), ("/services/T0AB/B1CD/abcdefghijkl0123", &["HOOK".to_string()][..]));
    assert!(vault.outgoing("hooks.example.com", &format!("{path}?x={}", azul_crypto::vectors::encode_hex(job["HOOK"].as_bytes())), &[]).is_err());
    assert!(vault.outgoing("other.example.com", &path, &[]).is_err() && vault.outgoing("evil.example", &path, &[]).is_err());
    assert!(vault.outgoing("hooks.example.com", &format!("/echo{path}"), &[]).is_err());
    let (vault, _) = Vault::new(&values(&[("DATABASE", "postgres://app:pass-word-12345@db.example.com/app")]), &BTreeMap::new(), BTreeSet::new()).unwrap();
    assert_eq!((vault.found_in(b"x=pass-word-12345"), vault.found_in(b"db.example.com/app")), (Some("DATABASE"), None));
}

#[test]
fn a_value_in_the_job_is_found_in_every_plain_form() {
    let (vault, job) = Vault::new(&values(&[("KEY", KEY), ("PIN", "12345")]), &BTreeMap::new(), BTreeSet::from(["KEY".to_string()])).unwrap();
    assert_eq!(&*job["KEY"], KEY);
    let all = base64_encode(KEY.as_bytes());
    let wrapped = all.as_bytes().chunks(19).map(|line| String::from_utf8_lossy(line).into_owned()).collect::<Vec<_>>().join("\n");
    let hex = azul_crypto::vectors::encode_hex(KEY.as_bytes());
    for text in [
        KEY.to_string(),
        format!("x{}y", KEY.replace('\n', "\\n")),
        KEY.replace('\n', "\r\n"),
        "a QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo= b".to_string(),
        all.clone(),
        wrapped,
        base64_encode(format!("a{KEY}").as_bytes()),
        base64_encode(format!("ab{KEY}c").as_bytes()),
        hex.to_uppercase(),
        hex.as_bytes().chunks(2).map(|pair| String::from_utf8_lossy(pair).into_owned()).collect::<Vec<_>>().join(" "),
    ] {
        assert_eq!(vault.found_in(text.as_bytes()), Some("KEY"), "{text}");
        assert_eq!(vault.inside(text.as_bytes()), Some("KEY"), "{text}");
    }
    assert_eq!(vault.found_in(b"12345 and a lot of other text that is harmless"), None, "a short value is in many texts");
    let names = |list: &[&str]| list.iter().map(|name| (*name).to_string()).collect::<BTreeSet<_>>();
    assert!(vault.is_sealed(&names(&["KEY", "PIN"])) && !vault.is_sealed(&names(&["PIN"])) && vault.holds(&names(&["PIN"])) && !vault.holds(&names(&["OTHER"])));
}

#[test]
fn a_value_is_found_behind_the_escapes_of_json() {
    let (vault, _) = Vault::new(&values(&[("WORDS", "pa&ss<w\"ord\\1/\u{fc}\u{1f600}")]), &hosts(&[]), BTreeSet::new()).unwrap();
    let plain = serde_json::to_string("a pa&ss<w\"ord\\1/\u{fc}\u{1f600} b").unwrap();
    // as Go writes it, letter by letter, and as a text of JSON in JSON
    let go = plain.replace('&', "\\u0026").replace('<', "\\u003C").replace('/', "\\/").replace('\u{fc}', "\\u00fc").replace('\u{1f600}', "\\ud83d\\uDE00");
    let every: String = "pa&ss<w\"ord\\1/\u{fc}\u{1f600}".encode_utf16().map(|unit| format!("\\u{unit:04x}")).collect();
    let twice = serde_json::to_string(&go).unwrap();
    for text in [&plain, &go, &every, &twice] {
        assert_eq!(vault.found_in(text.as_bytes()), Some("WORDS"), "{text}");
    }
    for text in ["pa\\u0026", "\\", "\\u", "\\u12", "\\ud83d", "\\ud83d\\u0041 and more", "\\x \\\\ \\\"", "\\u00zz\\u"] {
        assert_eq!(vault.found_in(text.as_bytes()), None, "{text}");
    }
}

#[test]
fn a_body_is_handed_on_until_the_secret_and_not_a_byte_of_it() {
    let (vault, _) = Vault::new(&values(&[("KEY", TOKEN)]), &BTreeMap::new(), BTreeSet::new()).unwrap();
    for before in [0, 1, HELD_BACK - 10, WINDOW - 20, WINDOW, 3 * WINDOW + 7] {
        let text = [vec![b'.'; before], TOKEN.as_bytes().to_vec(), vec![b'.'; 2 * WINDOW]].concat();
        let mut guarded = vault.guard(text.as_slice());
        let mut out = Vec::new();
        assert!(guarded.read_to_end(&mut out).is_err(), "{before}");
        assert_eq!(guarded.found(), Some("KEY"));
        assert!(out.len() <= before && out.iter().all(|b| *b == b'.'), "{before}: {}", out.len());
    }
    let clean: Vec<u8> = (0..5 * WINDOW).map(|at| b'a' + (at % 23) as u8).collect();
    let mut out = Vec::new();
    vault.guard(clean.as_slice()).read_to_end(&mut out).unwrap();
    assert!(out == clean);
}

#[test]
fn what_leaves_as_a_file_is_searched_for_the_values_that_the_job_has() {
    let root = crate::scratch::Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-door-files-{}", std::process::id())));
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    let (vault, job) = Vault::new(&values(&[("KEY", KEY), ("NPM_TOKEN", TOKEN)]), &hosts(&[("NPM_TOKEN", &["registry.npmjs.org"])]), BTreeSet::new()).unwrap();
    std::fs::write(root.join("a/b/stand-in"), job["NPM_TOKEN"].as_bytes()).unwrap();
    assert_eq!(vault.in_files(&root.join("a")).unwrap(), None, "a stand-in is worth nothing");
    std::fs::write(root.join("a/b/loot"), base64_encode(KEY.as_bytes())).unwrap();
    assert_eq!(vault.in_files(&root.join("a")).unwrap(), Some(("KEY".to_string(), root.join("a/b/loot"))));
    std::fs::remove_file(root.join("a/b/loot")).unwrap();
    std::fs::write(root.join("a").join(azul_crypto::vectors::encode_hex(&KEY.as_bytes()[..60])), "").unwrap();
    assert_eq!(vault.in_files(&root.join("a")).unwrap(), None, "a part of a value is no value");
    let (vault, _) = Vault::new(&values(&[("KEY", TOKEN)]), &BTreeMap::new(), BTreeSet::new()).unwrap();
    std::fs::write(root.join("a").join(TOKEN), "").unwrap();
    assert_eq!(vault.in_files(&root.join("a")).unwrap(), Some(("KEY".to_string(), root.join("a"))));
    std::fs::remove_file(root.join("a").join(TOKEN)).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(azul_crypto::vectors::encode_hex(TOKEN.as_bytes()), root.join("a/link")).unwrap();
        assert!(vault.in_files(&root.join("a")).unwrap().is_some());
    }
    let forms = other_forms(TOKEN);
    assert!(forms.contains(&azul_crypto::vectors::encode_hex(TOKEN.as_bytes())) && !forms.iter().any(|form| form == TOKEN), "{forms:?}");
}

#[test]
fn what_is_in_many_files_is_not_taken_for_a_secret() {
    let json = "{\n  \"type\": \"service_account\",\n  \"private_key\": \"-----BEGIN PRIVATE KEY-----\\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\\n-----END PRIVATE KEY-----\\n\"\n}";
    let (vault, _) = Vault::new(&values(&[("ACCOUNT", json), ("CERT", KEY)]), &BTreeMap::new(), BTreeSet::new()).unwrap();
    for text in ["-----BEGIN KEY-----", "-----BEGIN PRIVATE KEY-----", "\"type\": \"service_account\",", "-----END PRIVATE KEY-----"] {
        assert_eq!(vault.found_in(text.as_bytes()), None, "{text}");
    }
    assert_eq!(vault.found_in(b"x \"private_key\": \"-----BEGIN PRIVATE KEY-----\\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\\n-----END PRIVATE KEY-----\\n\" y"), Some("ACCOUNT"));
    // the name of an account that stands in the files of the repository
    let words = BTreeSet::from(["USER_NAME".to_string(), "REGION".to_string()]);
    let (vault, job) = Vault::with(&values(&[("USER_NAME", "mapsforprint"), ("REGION", "us-east-1")]), &hosts(&[("REGION", &["a.example"])]), BTreeSet::new(), &words).unwrap();
    assert_eq!(vault.found_in(b"/repos/mapsforprint/site us-east-1"), None);
    assert_eq!(vault.found_in(job["REGION"].as_bytes()), Some("REGION"), "its stand-in is no word");
}

/// A job holds KEY itself and knows PASSWORD by its stand-in; a host told it the value of PASSWORD. It asks for names below a wildcard that is open.
#[test]
fn a_value_in_the_name_of_a_host_is_found_in_small_letters_and_with_dots_in_it() {
    let password = "Xk7-Qw9ZrT2-Lm4";
    let (vault, job) = Vault::new(&values(&[("KEY", TOKEN), ("PASSWORD", password)]), &hosts(&[("PASSWORD", &["a.example"])]), BTreeSet::new()).unwrap();
    for (secret, value) in [("KEY", TOKEN), ("PASSWORD", password)] {
        let small = value.to_ascii_lowercase();
        let (one, two) = small.split_at(9);
        let hex = azul_crypto::vectors::encode_hex(value.as_bytes());
        for name in [value.to_string(), small.clone(), format!("{one}.{two}"), hex.to_ascii_uppercase(), hex] {
            assert_eq!(vault.found_in_host(&format!("{name}.evil.example")), Some(secret), "{name}");
        }
    }
    for name in ["registry.npmjs.org", "static.crates.io", &format!("{}.evil.example", job["PASSWORD"].to_ascii_lowercase())] {
        assert_eq!(vault.found_in_host(name), None, "{name}");
    }
}
