//! A control database that answers: a Hrana server on a local port that takes every statement
//! and answers it with no rows (a batch's steps each with an empty result, its rollback step not
//! run). The reads of a page go past their query to whatever they do after it, which a database
//! that cannot be reached never lets them reach.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

/// The answer to one pipeline request body.
fn answer(body: &[u8]) -> serde_json::Value {
    use serde_json::json;
    let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let empty = json!({"cols": [], "rows": [], "affected_row_count": 0, "last_insert_rowid": null});
    let results: Vec<serde_json::Value> = v["requests"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|r| match r["type"].as_str().unwrap_or_default() {
            "execute" => json!({"type": "ok", "response": {"type": "execute", "result": empty}}),
            "batch" => {
                let steps = r["batch"]["steps"].as_array().cloned().unwrap_or_default();
                let step_results: Vec<serde_json::Value> = steps
                    .iter()
                    .map(|s| {
                        if s["condition"]["type"] == "not" {
                            serde_json::Value::Null
                        } else {
                            empty.clone()
                        }
                    })
                    .collect();
                let step_errors = vec![serde_json::Value::Null; steps.len()];
                json!({"type": "ok", "response": {"type": "batch", "result": {"step_results": step_results, "step_errors": step_errors}}})
            }
            "get_autocommit" => json!({"type": "ok", "response": {"type": "get_autocommit", "is_autocommit": true}}),
            other => json!({"type": "ok", "response": {"type": other}}),
        })
        .collect();
    json!({"baton": null, "base_url": null, "results": results})
}

/// Starts the server on a free local port; its URL (`http://127.0.0.1:<port>`) and the number
/// of requests it answered so far.
pub fn start() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let url = format!("http://{}", listener.local_addr().expect("its address"));
    let answered = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = answered.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let count = count.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(match stream.try_clone() {
                    Ok(s) => s,
                    Err(_) => return,
                });
                let mut stream = stream;
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    return;
                }
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            length = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut body = vec![0u8; length];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                let out = if first.starts_with("POST") {
                    count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    answer(&body).to_string()
                } else {
                    String::new()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                    out.len()
                );
                let _ = stream.flush();
            });
        }
    });
    (url, answered)
}
