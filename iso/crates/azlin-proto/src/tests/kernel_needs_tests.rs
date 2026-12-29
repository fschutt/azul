//! RF32 step 1: the userland's kernel needs are held by the fragments, by a built `.config`, and
//! by every sysctl init writes.

use crate::kernel_needs::{
    missing, sysctl_has_option, value_of, Consumer, NEEDS, SYSCTLS_WITHOUT_OPTION,
};
use crate::pins::{gate, source};

fn read(rel: &str) -> String {
    std::fs::read_to_string(gate::repo().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The common fragment, then an architecture's: a later line sets the option again.
fn merged(arch: &str) -> String {
    format!(
        "{}\n{}\n",
        read("iso/kernel/common.config"),
        read(&format!("iso/kernel/{arch}.config"))
    )
}

#[test]
fn a_need_names_its_consumer_and_its_reason_and_appears_once_per_consumer() {
    let mut seen = std::collections::BTreeSet::new();
    for n in NEEDS {
        assert!(
            !n.option.is_empty() && !n.option.starts_with("CONFIG_"),
            "{}",
            n.option
        );
        assert!(
            !n.consumer.text().is_empty() && !n.why.is_empty(),
            "{}",
            n.option
        );
        assert!(
            seen.insert((n.option, n.consumer.text())),
            "{}: twice for one consumer",
            n.option
        );
    }
    assert!(
        NEEDS.iter().any(|n| !n.want),
        "the unwanted options are rows too"
    );
}

/// (a) The fragments hold every need: the common fragment with each architecture's on top. A need
/// that is only in one architecture's fragment is not a need of the image.
#[test]
fn the_fragments_hold_every_need() {
    for arch in ["x86", "arm64"] {
        let cfg = merged(arch);
        let bad: Vec<String> = NEEDS
            .iter()
            .filter_map(|n| {
                let v = value_of(&cfg, n.option);
                let ok = if n.want {
                    v == Some("y")
                } else {
                    v != Some("y")
                };
                (!ok).then(|| {
                    format!(
                        "{arch}: CONFIG_{} is {v:?}, the image {} it ({}: {})",
                        n.option,
                        if n.want { "needs" } else { "must not have" },
                        n.consumer.text(),
                        n.why
                    )
                })
            })
            .collect();
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}

/// Landlock works only when it is in the list of security modules that the kernel starts, whatever
/// `CONFIG_SECURITY_LANDLOCK` says.
#[test]
fn the_kernel_starts_landlock() {
    for arch in ["x86", "arm64"] {
        assert_eq!(
            value_of(&merged(arch), "LSM"),
            Some("\"landlock\""),
            "{arch}"
        );
    }
}

/// (b) A built `.config` is judged by `missing`, which the harness calls after the kernel build.
#[test]
fn a_built_config_is_judged_by_the_needs() {
    let good = NEEDS
        .iter()
        .filter(|n| n.want)
        .map(|n| format!("CONFIG_{}=y\n", n.option))
        .chain(
            NEEDS
                .iter()
                .filter(|n| !n.want)
                .map(|n| format!("# CONFIG_{} is not set\n", n.option)),
        )
        .collect::<String>();
    assert!(missing(&good).is_empty(), "{:?}", missing(&good));
    let without = good.replace(
        "CONFIG_SYN_COOKIES=y\n",
        "# CONFIG_SYN_COOKIES is not set\n",
    );
    let m = missing(&without);
    assert_eq!(m.len(), 1, "{m:?}");
    assert_eq!(m[0].option, "SYN_COOKIES");
    assert_eq!(m[0].consumer, Consumer::Sysctl("net.ipv4.tcp_syncookies"));
    // a wanted option the config never mentions is missing; an unwanted one that is on is too
    let never = good.replace("CONFIG_FILE_LOCKING=y\n", "");
    assert!(missing(&never).iter().any(|n| n.option == "FILE_LOCKING"));
    let on = good.replace("# CONFIG_IO_URING is not set\n", "CONFIG_IO_URING=y\n");
    assert!(missing(&on).iter().any(|n| n.option == "IO_URING"));
    assert_eq!(
        value_of("CONFIG_A=y\nCONFIG_A=n\n", "A"),
        Some("n"),
        "the last line wins"
    );
    assert_eq!(value_of("# CONFIG_A is not set\n", "A"), Some("n"));
    assert_eq!(
        value_of("CONFIG_AB=y\n", "A"),
        None,
        "a longer name is not this option"
    );
}

/// The keys of init's `SYSCTLS`, from its source: the first string of each pair.
fn init_sysctl_keys() -> Vec<String> {
    let src = read("iso/crates/azinit/src/init/mod.rs");
    let toks = source::lex(&src);
    let at = toks
        .windows(2)
        .position(|w| w[0].is_ident("SYSCTLS") && w[1].is_punct(':'))
        .expect("init/mod.rs defines SYSCTLS");
    let open = toks[at..]
        .iter()
        .position(|t| t.is_punct('='))
        .map(|i| at + i)
        .expect("SYSCTLS has a value");
    let mut keys = Vec::new();
    let (mut depth, mut strings) = (0i32, 0usize);
    for t in &toks[open + 1..] {
        match t {
            source::Tok::Punct('[') => depth += 1,
            source::Tok::Punct(']') => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            source::Tok::Str(s) => {
                if strings % 2 == 0 {
                    keys.push(s.clone());
                }
                strings += 1;
            }
            _ => {}
        }
    }
    keys
}

/// (c) Every sysctl init writes names the option that makes its key exist, or says why none does;
/// and a sysctl row names a key init writes (a row read from nothing fails a build for no reason).
#[test]
fn every_sysctl_init_writes_has_its_option() {
    let keys = init_sysctl_keys();
    assert!(keys.len() >= 20, "the scan found init's sysctls: {keys:?}");
    assert!(keys.iter().any(|k| k == "net.ipv4.tcp_syncookies"));
    let orphans: Vec<&String> = keys.iter().filter(|k| !sysctl_has_option(k)).collect();
    assert!(
        orphans.is_empty(),
        "init writes sysctls whose kernel option no row of NEEDS names (add the row with its option, or list the key in SYSCTLS_WITHOUT_OPTION with a reason): {orphans:?}"
    );
    for n in NEEDS {
        if let Consumer::Sysctl(c) = n.consumer {
            let used = keys
                .iter()
                .any(|k| k == c || (c.ends_with('.') && k.starts_with(c)));
            assert!(used, "CONFIG_{}: no sysctl of init is {c}", n.option);
        }
    }
    for (k, why) in SYSCTLS_WITHOUT_OPTION {
        assert!(keys.iter().any(|x| x == k) && !why.is_empty(), "{k}");
    }
}
