//! The native HTTP transport for the Hrana client (reqwest + rustls with the bundled webpki roots).

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use azlin_proto::hrana::{Client, HttpPost};

#[derive(Clone)]
pub struct Reqwest {
    client: reqwest::Client,
}

impl Reqwest {
    pub fn new(timeout: Duration) -> Self {
        Reqwest {
            client: build_client(timeout),
        }
    }

    pub fn inner(&self) -> &reqwest::Client {
        &self.client
    }
}

pub fn build_client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .use_rustls_tls()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(10))
        .user_agent(format!("azctl/{}", azlin_proto::version()))
        .build()
        .expect("reqwest client")
}

impl HttpPost for Reqwest {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        Box::pin(async move {
            let mut req = self
                .client
                .post(url)
                .header("content-type", "application/json")
                .body(body);
            if let Some(t) = bearer {
                req = req.bearer_auth(t);
            }
            let resp = req.send().await.map_err(|e| e.to_string())?;
            let status = resp.status().as_u16();
            let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
            Ok((status, bytes.to_vec()))
        })
    }
}

pub type ControlClient = Client<Reqwest>;

pub fn control_client(url: &str, token: Option<String>) -> ControlClient {
    Client::new(Reqwest::new(Duration::from_secs(20)), url, token)
}
