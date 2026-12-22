use std::sync::{Arc, Mutex};

use azul_css::AzString;

use super::{HostTransport, HttpAnswer, HttpFailure, HttpRequest, HttpSender};
use crate::{Seams, StorageDrive, StorageS3Config, SyncErrorKind};

/// A client that writes down what it is asked to send, and answers what the test says.
struct Client {
    asked: Arc<Mutex<Vec<HttpRequest>>>,
    answer: Result<HttpAnswer, HttpFailure>,
}

impl HttpSender for Client {
    fn send(&self, request: HttpRequest) -> Result<HttpAnswer, HttpFailure> {
        self.asked.lock().unwrap().push(request);
        self.answer.clone()
    }
}

fn az(text: &str) -> AzString {
    AzString::from(text.to_string())
}

fn config(endpoint: &str) -> StorageS3Config {
    StorageS3Config::create(az(endpoint), az("eu-central-1"), az("app-files"), az("KEY-ID"), az("the secret key"))
}

type Asked = Arc<Mutex<Vec<HttpRequest>>>;

fn drive(config: &StorageS3Config, answer: Result<HttpAnswer, HttpFailure>) -> (StorageDrive, Asked) {
    let asked = Asked::default();
    let client = Client { asked: Arc::clone(&asked), answer };
    let seams = Seams::new(std::env::temp_dir().join("sdk-net-nothing-is-written-here")).with_http(client);
    (StorageDrive::s3_with(seams, config).unwrap(), asked)
}

fn ok(body: &[u8]) -> Result<HttpAnswer, HttpFailure> {
    let headers = vec![("Content-Length".into(), body.len().to_string()), ("ETag".into(), "\"t\"".into())];
    Ok(HttpAnswer { status: 200, headers, body: body.to_vec() })
}

#[test]
fn a_file_of_a_bucket_goes_through_the_client_of_the_host_signed() {
    let (drive, asked) = drive(&config("https://s3.example.org"), ok(b"hello"));
    let space = drive.space(az("exports")).unwrap();
    assert_eq!(space.get(az("a b.txt")).unwrap().data.as_ref(), b"hello");
    space.put(az("c.txt"), b"new".to_vec().into()).unwrap();
    let asked = asked.lock().unwrap();
    let get = asked.iter().find(|r| r.method == "GET").unwrap();
    assert_eq!(get.url, "https://app-files.s3.example.org/exports/a%20b.txt");
    let put = asked.iter().find(|r| r.method == "PUT").unwrap();
    assert_eq!((put.url.as_str(), put.body.as_slice()), ("https://app-files.s3.example.org/exports/c.txt", &b"new"[..]));
    for request in asked.iter() {
        let signature = request.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("authorization")).unwrap();
        assert!(signature.1.contains("Credential=KEY-ID/") && signature.1.contains("eu-central-1"), "{}", signature.1);
        assert!(request.timeout_secs > 0 && !format!("{request:?}").contains("the secret key"));
    }
    assert!(put.send_timeout_secs > 0 && put.max_answer > 0, "an answer to an upload is short");
}

#[test]
fn a_server_without_bucket_names_gets_the_bucket_in_the_path() {
    let config = config("http://127.0.0.1:9000").with_path_style(true).with_session_token(az("token"));
    let (drive, asked) = drive(&config, ok(b"x"));
    drive.space(az("docs")).unwrap().get(az("a.txt")).unwrap();
    let asked = asked.lock().unwrap();
    assert_eq!(asked[0].url, "http://127.0.0.1:9000/app-files/docs/a.txt");
    assert!(asked[0].headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("x-amz-security-token") && value == "token"));
}

#[test]
fn a_bucket_elsewhere_is_reached_encrypted_or_not_at_all() {
    let kind = |endpoint: &str| {
        let seams = Seams::new(std::env::temp_dir()).with_http(Client { asked: Asked::default(), answer: ok(b"") });
        StorageDrive::s3_with(seams, &config(endpoint)).err().map(|e| e.kind)
    };
    for elsewhere in ["http://s3.example.org", "HTTP://minio.lan:9000", "http://10.0.0.5:9000", "http://localhost.example.org"] {
        assert_eq!(kind(elsewhere), Some(SyncErrorKind::InvalidConfig), "{elsewhere}");
    }
    for fine in ["https://s3.example.org", "http://localhost:9000", "http://127.0.0.1:9000", "http://[::1]:9000"] {
        assert_eq!(kind(fine), None, "{fine}");
    }
}

#[test]
fn what_a_client_says_of_a_failure_names_no_secret() {
    let url = "https://app-files.s3.example.org/a?X-Amz-Signature=abcdef0123";
    for (failure, says) in [
        (HttpFailure::TimedOut, "timed out"),
        (HttpFailure::NoSuchHost(format!("{url}: no answer")), "did not resolve"),
        (HttpFailure::Other(format!("Connection failed: {url}")), "Connection failed"),
    ] {
        let (drive, _) = drive(&config("https://s3.example.org"), Err(failure));
        let error = drive.space(az("docs")).unwrap().get(az("a.txt")).unwrap_err();
        assert_eq!(error.kind, SyncErrorKind::Transport);
        assert!(error.message.as_str().contains(says) && !error.message.as_str().contains("abcdef0123"), "{error:?}");
    }
}

/// The signed traffic of the service has a transport of its own. This one never carries it.
#[test]
fn the_client_of_the_host_is_not_asked_for_a_server_of_the_service() {
    let (drive, asked) = drive(&config("https://storage.azlin.io"), ok(b"x"));
    assert!(drive.space(az("docs")).unwrap().get(az("a.txt")).is_err());
    assert!(asked.lock().unwrap().is_empty());
    let _ = HostTransport;
}
