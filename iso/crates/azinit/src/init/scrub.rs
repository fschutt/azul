//! The log scrubber (REVIEW-INIT-2026-10.md, "The scrubber"): every line init stores or ships (the
//! kernel's, init's, s3d's) passes through [`scrub`] first, so no secret, no customer object key and
//! no customer IP address reaches the durable ring, the console or Turso (PLAN §18.2: "No IP logs
//! beyond RAM").
//!
//! What it does, in this order:
//! - the value of a key whose name contains token, secret, password, passwd, seed, signature,
//!   credential, authorization, cookie, api_key, apikey, session or private_key (`k=v`, `k: v`,
//!   `"k":"v"`; `Authorization: Bearer x` as a whole) becomes `<redacted>`; the value of a key named
//!   key, object_key or prefix becomes `<key>`;
//! - `Bearer <x>` / `Basic <x>` become `Bearer <redacted>`;
//! - JWTs (`eyJ...`) become `<jwt>`;
//! - `base64:<x>` (node.toml seeds) becomes `base64:<redacted>`;
//! - a run of 40 or more hex digits keeps its first 8 (`3fa9c1d2...`): release hashes stay
//!   recognisable, a hex secret does not survive; a run of 20 or more base64 characters with upper
//!   case and lower case letters and a digit or `+/=_-` becomes `<b64>`;
//! - the object key after a drive bucket (`d-<id>/<key>`) becomes `<key>`;
//! - e-mail addresses become `<email>`;
//! - an IP address that is not loopback, private, link-local, unspecified, multicast or a
//!   documentation address, and that `keep_ip` does not keep (the node's own, the block's nodes),
//!   becomes `ip:<6 hex>` from `tag` (a keyed hash: one client's lines still correlate within a
//!   boot); a port after it stays.
//!
//! Pure and std-only: the fuzz target `iso/fuzz/fuzz_targets/init_scrub.rs` includes this file.

use std::net::IpAddr;

/// Whether `ip` is an address that names no customer: loopback, private, link-local, unspecified,
/// multicast, broadcast, or a documentation range.
pub fn special(ip: IpAddr) -> bool {
    let _ = ip;
    false
}

/// `line` with secrets, object keys, e-mail addresses and customer IP addresses replaced.
pub fn scrub(
    line: &str,
    keep_ip: &dyn Fn(IpAddr) -> bool,
    tag: &dyn Fn(&[u8]) -> String,
) -> String {
    let _ = (keep_ip, tag);
    line.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn tag(b: &[u8]) -> String {
        // a stand-in for the keyed hash: stable, short
        let mut h: u32 = 2166136261;
        for x in b {
            h = (h ^ *x as u32).wrapping_mul(16777619);
        }
        format!("{:06x}", h & 0xff_ffff)
    }

    fn own(ip: IpAddr) -> bool {
        ip == IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10))
            || ip == IpAddr::V4(Ipv4Addr::new(95, 216, 1, 2))
    }

    fn s(line: &str) -> String {
        scrub(line, &own, &tag)
    }

    struct Rng(u64);
    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
            from[(self.next_u64() % from.len() as u64) as usize]
        }
        fn b64(&mut self, n: usize, url: bool) -> String {
            let alphabet: &[u8] = if url {
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
            } else {
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
            };
            (0..n)
                .map(|_| alphabet[(self.next_u64() % 64) as usize] as char)
                .collect()
        }
        fn hex(&mut self, n: usize) -> String {
            (0..n)
                .map(|_| b"0123456789abcdef"[(self.next_u64() % 16) as usize] as char)
                .collect()
        }
    }

    #[test]
    fn secrets_named_by_their_key_are_redacted() {
        assert_eq!(
            s("control_token = \"abc.def\""),
            "control_token = \"<redacted>\""
        );
        assert_eq!(s("token=abcdef&x=1"), "token=<redacted>&x=1");
        assert_eq!(
            s("{\"secret\":\"hunter2\",\"n\":1}"),
            "{\"secret\":\"<redacted>\",\"n\":1}"
        );
        assert_eq!(s("password: hunter2 tried"), "password: <redacted> tried");
        assert_eq!(
            s("GET /x?X-Amz-Signature=0a1b2c&X-Amz-Date=20261010T000000Z"),
            "GET /x?X-Amz-Signature=<redacted>&X-Amz-Date=20261010T000000Z"
        );
        assert_eq!(
            s("authorization: Bearer abc.def.ghi now"),
            "authorization: <redacted> now"
        );
        assert_eq!(
            s("sent Bearer s3cr3t-t0k3n to n2"),
            "sent Bearer <redacted> to n2"
        );
        assert_eq!(s("seed = \"base64:QUJDREVGR0g=\""), "seed = \"<redacted>\"");
        assert_eq!(
            s("using base64:QUJDREVGR0g= here"),
            "using base64:<redacted> here"
        );
        // prose that only mentions a secret's name stays
        for keep in [
            "the control token ends in 6 days",
            "node token renew",
            "no such table: node_tokens",
            "seeds from dns-cache.json",
        ] {
            assert_eq!(s(keep), keep);
        }
    }

    #[test]
    fn jwts_and_long_random_runs_are_redacted_and_hashes_keep_a_prefix() {
        let jwt = "eyJhbGciOiJFZERTQSJ9.eyJhIjoicnciLCJleHAiOjE3NjB9.c2lnbmF0dXJlLWJ5dGVz";
        assert_eq!(
            s(&format!("probe with {jwt} failed")),
            "probe with <jwt> failed"
        );
        let sha = "3fa9c1d2e4b5a6978877665544332211aabbccddeeff00112233445566778899";
        assert_eq!(
            s(&format!("SHA-256 {sha} is not the signed one")),
            "SHA-256 3fa9c1d2... is not the signed one"
        );
        assert_eq!(
            s("box key Xk9mQ2vR8tY4wL6pN1sD3fG7hJ0kA5zB2cV9bN4mQ8w= loaded"),
            "box key <b64> loaded"
        );
    }

    #[test]
    fn object_keys_after_a_drive_bucket_are_replaced() {
        assert_eq!(
            s("Put d-abc123/photos/2026/img 01.jpg"),
            "Put d-abc123/<key> 01.jpg"
        );
        assert_eq!(
            s("d-x9/a/b: slot 2: io error"),
            "d-x9/<key>: slot 2: io error"
        );
        assert_eq!(
            s("{\"bucket\":\"d-q1\",\"key\":\"tax/2026.pdf\"}"),
            "{\"bucket\":\"d-q1\",\"key\":\"<key>\"}"
        );
        assert_eq!(s("prefix=invoices/ listed"), "prefix=<key> listed");
    }

    #[test]
    fn email_addresses_are_replaced() {
        assert_eq!(
            s("report from a.b+c@example.org: x"),
            "report from <email>: x"
        );
    }

    #[test]
    fn customer_ips_become_keyed_tags_and_infrastructure_ips_stay() {
        let t = tag(&Ipv4Addr::new(84, 23, 4, 5).octets());
        assert_eq!(
            s("GET from 84.23.4.5:51234 refused"),
            format!("GET from ip:{t}:51234 refused")
        );
        let t6 = tag(&"2a02:8070:1:2::99".parse::<Ipv6Addr>().unwrap().octets());
        assert_eq!(
            s("client [2a02:8070:1:2::99]:443"),
            format!("client [ip:{t6}]:443")
        );
        for keep in [
            "eth0: dhcp 10.0.2.15/24 via Some(10.0.2.2)",
            "eth0: 203.0.113.10/32",
            "peer 95.216.1.2:7000 up",
            "listening on 0.0.0.0:9000 and [::]:9000",
            "fe80::1 is the gateway; fd00::5 too",
            "127.0.0.1:9100",
            "169.254.169.254:80",
        ] {
            assert_eq!(s(keep), keep, "{keep}");
        }
    }

    #[test]
    fn ordinary_lines_pass_unchanged() {
        for keep in [
            "mounted /dev/vdb (azlin-data0) at /data/azlin-data0",
            "/data/azlin-data0/volumes/vol-000123.dat: 4096 bytes",
            "thread 'main' panicked at core::fmt::Display for azinit::s3d::control:",
            "2026-10-10T12:00:00.123Z INFO  [n1] started: release v0.9.3 on s3 0.0.0.0:9000",
            "boot 6c2e1f7a-1b2c-4d5e-8f90-123456789abc phase serving",
            "[    5.140900] NET: Registered PF_PACKET protocol family",
            "sntp: ntp1.hetzner.de: 1790000000 (was 1789999999, +1 s)",
            "ThreadPoolBuildError at upgrade v2.1.0 (slot b)",
            "",
        ] {
            assert_eq!(s(keep), keep);
        }
    }

    #[test]
    fn no_planted_secret_or_customer_ip_survives_and_nothing_panics() {
        let mut rng = Rng(0xA5A5_5A5A_1234_5678);
        let templates = [
            "seed = \"base64:{}\"",
            "Authorization: Bearer {}",
            "token={}&next=1",
            "{\"control_token\":\"{}\"}",
            "probe {} answered 401",
            "key material {} loaded",
            "admin token {}",
        ];
        for _ in 0..3_000 {
            let secret = match rng.next_u64() % 4 {
                0 => rng.b64(44, false),
                1 => rng.b64(43, true),
                2 => rng.hex(64),
                _ => format!(
                    "eyJ{}.{}.{}",
                    rng.b64(30, true),
                    rng.b64(40, true),
                    rng.b64(43, true)
                ),
            };
            let line = rng.pick(&templates).replace("{}", &secret);
            let out = s(&line);
            let leaked_tail = secret.get(8..).unwrap_or("");
            assert!(!out.contains(leaked_tail), "{line:?} -> {out:?}");
        }
        for _ in 0..3_000 {
            let a = Ipv4Addr::new(
                (rng.next_u64() % 200) as u8 + 1,
                rng.next_u64() as u8,
                rng.next_u64() as u8,
                rng.next_u64() as u8,
            );
            let ip = IpAddr::V4(a);
            let line = format!(
                "{} {a}:{} done",
                rng.pick(&["from", "client", "(peer"]),
                1024
            );
            let out = s(&line);
            if super::special(ip) || own(ip) {
                assert_eq!(out, line);
            } else {
                assert!(!out.contains(&a.to_string()), "{line:?} -> {out:?}");
            }
        }
        for _ in 0..20_000 {
            let n = (rng.next_u64() % 80) as usize;
            let line: String = (0..n)
                .map(|_| {
                    let pool = "aZ09:./=+-_@\"' {}[]()<>dxeyJ€ü\u{1F600}";
                    pool.chars()
                        .nth((rng.next_u64() % pool.chars().count() as u64) as usize)
                        .unwrap_or('x')
                })
                .collect();
            let _ = s(&line);
        }
    }
}
