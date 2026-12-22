#![no_main]
//! Any request through the S3 front as the listeners run it (s3s with azinit's `s3_config` before
//! the stub store of `s3d::s3::stub`): the router, path and key validation, SigV4 / presign parsing
//! and canonicalisation, the POST form parser and the XML bodies never panic (a panic aborts s3d).
//! Inputs with `sign` are signed with the stub key, so they get past the signature check to the
//! operations' parsers.
use std::sync::OnceLock;

use arbitrary::Arbitrary;
use azinit::s3d::s3::stub;
use libfuzzer_sys::fuzz_target;

#[derive(Arbitrary, Debug)]
struct Input {
    method: u8,
    path: String,
    query: Vec<(String, String)>,
    raw_query: Option<String>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    sign: bool,
}

const METHODS: [&str; 6] = ["GET", "PUT", "POST", "DELETE", "HEAD", "OPTIONS"];

fn rt() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime")
    })
}

fn front() -> &'static s3s::service::S3Service {
    static FRONT: OnceLock<s3s::service::S3Service> = OnceLock::new();
    FRONT.get_or_init(|| stub::front(azinit::s3d::s3::s3_config()).0)
}

fn unsigned(input: &Input, method: &str, path: &str) -> Option<http::Request<s3s::Body>> {
    let uri = match &input.raw_query {
        Some(q) => format!("{path}?{q}"),
        None => path.to_string(),
    };
    let mut b = http::Request::builder()
        .method(method)
        .uri(uri)
        .header("host", stub::HOST);
    for (k, v) in &input.headers {
        b = b.header(k.as_str(), v.as_str());
    }
    b.body(s3s::Body::from(input.body.clone())).ok()
}

fuzz_target!(|input: Input| {
    let method = METHODS
        .get(usize::from(input.method) % METHODS.len())
        .copied()
        .unwrap_or("GET");
    let path = format!("/{}", input.path.trim_start_matches('/'));
    let req = if input.sign {
        let q: Vec<(&str, &str)> = input
            .query
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let h: Vec<(&str, &str)> = input
            .headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        stub::try_signed(method, &path, &q, &h, &input.body, &stub::now_amz())
    } else {
        unsigned(&input, method, &path)
    };
    let Some(req) = req else { return };
    let _ = rt().block_on(front().call(req));
});
