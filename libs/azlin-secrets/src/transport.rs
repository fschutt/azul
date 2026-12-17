//! How the servers and the local database are reached.

use std::path::Path;

/// An HTTP request. Its headers and body can hold a token or a value, so it has no `Debug`.
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Option<String>,
}

pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// How the library reaches servers and the local database. [`crate::Builtin`] is the default; an app that reaches them
/// another way brings its own.
pub trait Transport: Send + Sync {
    /// Sends a request. An answer with an error status is an answer; `Err` is no answer.
    /// Redirects are returned as they are.
    fn http(&self, request: &HttpRequest) -> Result<HttpResponse, String>;

    /// Runs the statements in order on the SQLite file, stopping at the first that fails,
    /// and returns the lines of the output. Every query here selects one column.
    fn sqlite(&self, file: &Path, statements: &[String]) -> Result<Vec<String>, String>;
}
